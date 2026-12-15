//! #1061 generator-side schema consumer: byte-identical output proof.
//!
//! `NodeTypesGenerator` and `TypedCstGenerator` derive field facts from the
//! canonical `field_schema` module. These snapshots pin their full output on
//! a fixture exercising optional, repeat, multi-target choice, hidden-token,
//! and mandatory-plus-optional-same-field shapes, both raw and normalized.
//!
//! The raw-grammar snapshots were recorded BEFORE the single-derivation
//! refactor (which removes the generators' locally re-derived cardinality
//! helpers) and pass unchanged after it, proving the refactor changed
//! derivation, not results. The normalized node-types snapshot is likewise
//! byte-identical. The normalized typed-CST snapshot records the one
//! schema-mandated alignment: pre-change, hidden-token wrapper retention was
//! re-derived by walking raw field symbols, so after normalization replaced
//! wrappers with helpers the `_sep` target lost its wrapper and accessor;
//! post-change, retention follows the canonical schema and the accessor is
//! restored, agreeing with the node-types `_sep` type on the same grammar.

use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
use adze_tablegen::{NodeTypesGenerator, TypedCstGenerator};

fn token(name: &str, pattern: TokenPattern) -> Token {
    Token {
        name: name.to_string(),
        pattern,
        fragile: false,
    }
}

fn term(id: u16) -> Symbol {
    Symbol::Terminal(SymbolId(id))
}

fn non_term(id: u16) -> Symbol {
    Symbol::NonTerminal(SymbolId(id))
}

/// Fixture covering every shape the canonical schema resolves:
/// multi-target choice (`item`), repetition (`list`), a hidden-token target
/// (`_sep`), and a mandatory plus optional occurrence of one field in a
/// single alternative (`pair`).
fn schema_fixture() -> Grammar {
    let mut grammar = Grammar::new("schema_consumer".to_string());
    grammar.tokens.insert(
        SymbolId(1),
        token("num", TokenPattern::Regex(r"\d+".to_string())),
    );
    grammar.tokens.insert(
        SymbolId(2),
        token("word", TokenPattern::Regex("[a-z]+".to_string())),
    );
    grammar.tokens.insert(
        SymbolId(3),
        token("_sep", TokenPattern::Regex(r"\s+".to_string())),
    );
    for (id, name) in [(10u16, "start"), (11, "item"), (12, "list"), (13, "pair")] {
        grammar.rule_names.insert(SymbolId(id), name.to_string());
    }
    grammar.fields.insert(FieldId(1), "value".to_string());
    grammar.fields.insert(FieldId(2), "items".to_string());
    let mut pid = 0u16;
    let mut add =
        |grammar: &mut Grammar, lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>| {
            grammar.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs,
                precedence: None,
                associativity: None,
                fields,
                production_id: ProductionId(pid),
            });
            pid += 1;
        };
    // start -> item (field value on the single child).
    add(&mut grammar, 10, vec![non_term(11)], vec![(FieldId(1), 0)]);
    // item -> num | word (same-named field, different target kinds).
    add(&mut grammar, 11, vec![term(1)], vec![(FieldId(1), 0)]);
    add(&mut grammar, 11, vec![term(2)], vec![(FieldId(1), 0)]);
    // list -> word* (zero or more repeated children).
    add(
        &mut grammar,
        12,
        vec![Symbol::Repeat(Box::new(term(2)))],
        vec![(FieldId(2), 0)],
    );
    // pair -> item _sep? (mandatory plus optional occurrence of one field
    // in a single alternative; hidden-token target).
    add(
        &mut grammar,
        13,
        vec![non_term(11), Symbol::Optional(Box::new(term(3)))],
        vec![(FieldId(1), 0), (FieldId(1), 1)],
    );
    grammar
}

fn normalized_schema_fixture() -> Grammar {
    let mut grammar = schema_fixture();
    grammar.normalize();
    grammar
}

#[test]
fn test_node_types_schema_fixture_output() {
    let grammar = schema_fixture();
    let json = NodeTypesGenerator::new(&grammar)
        .generate()
        .expect("node types generate");
    insta::assert_snapshot!(json);
}

#[test]
fn test_typed_cst_schema_fixture_output() {
    let grammar = schema_fixture();
    let generated = TypedCstGenerator::new(&grammar).generate().to_string();
    insta::assert_snapshot!(generated);
}

#[test]
fn test_normalized_typed_cst_agrees_with_node_types_on_hidden_target() {
    // The schema names `_sep` as a target of `pair.value` on the normalized
    // grammar (see the node-types snapshot). The typed-CST output must cover
    // the same fact: a retained `SepToken` wrapper plus a per-target
    // accessor, not a first-type-only shortcut.
    let grammar = normalized_schema_fixture();
    let json = NodeTypesGenerator::new(&grammar)
        .generate()
        .expect("node types generate");
    assert!(
        json.contains("\"_sep\""),
        "node-types must admit the hidden target: {json}"
    );
    let generated = TypedCstGenerator::new(&grammar).generate().to_string();
    assert!(
        generated.contains("pub struct SepToken"),
        "hidden target wrapper must be retained"
    );
    assert!(
        generated.contains("pub fn value_sep"),
        "every admitted target kind gets an accessor"
    );
    assert!(
        generated.contains("pub fn value_item"),
        "the named target kind keeps its accessor"
    );
    assert_eq!(
        generated.matches("pub fn value (").count(),
        1,
        "the only bare `value` accessor is the single-target one on `Start`; \
         multi-target `pair.value` must split per kind"
    );
}

#[test]
fn test_node_types_normalized_agrees_with_raw_schema_fixture() {
    // Normalization must preserve canonical field facts: byte-identical JSON.
    let raw = NodeTypesGenerator::new(&schema_fixture())
        .generate()
        .expect("node types generate");
    let normalized = NodeTypesGenerator::new(&normalized_schema_fixture())
        .generate()
        .expect("node types generate");
    assert_eq!(normalized, raw, "normalization must preserve field facts");
}

#[test]
fn test_typed_cst_normalized_schema_fixture_output() {
    let grammar = normalized_schema_fixture();
    let generated = TypedCstGenerator::new(&grammar).generate().to_string();
    insta::assert_snapshot!(generated);
}

#[test]
fn test_normalized_hidden_target_downstream_accessor_matches_document() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fixture =
        std::env::temp_dir().join(format!("adze-hidden-cst-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(fixture.join("src")).unwrap();
    let manifest = format!(
        r#"[package]
name = "adze-hidden-cst-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
adze = {{ path = {:?}, default-features = false, features = ["pure-rust"] }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
"#,
        repository.join("runtime"),
        repository.join("tool"),
        repository.join("ir")
    );
    std::fs::write(fixture.join("Cargo.toml"), manifest).unwrap();
    // Seed the standalone consumer with the reviewed repository's versions.
    std::fs::copy(repository.join("Cargo.lock"), fixture.join("Cargo.lock")).unwrap();
    std::fs::write(
        fixture.join("build.rs"),
        include_str!("fixtures/typed_cst_hidden/build.rs"),
    )
    .unwrap();
    std::fs::write(
        fixture.join("src/lib.rs"),
        include_str!("fixtures/typed_cst_hidden/lib.rs"),
    )
    .unwrap();
    // A distinct target avoids nested Cargo locking the parent target.
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("typed-cst-hidden-consumer");
    let output = std::process::Command::new(env!("CARGO"))
        .args(["test", "--offline", "--manifest-path"])
        .arg(fixture.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", target)
        .output()
        .expect("run actual downstream generated accessor control");
    assert!(
        output.status.success(),
        "downstream fixture retained at {}\nstdout:\n{}\nstderr:\n{}",
        fixture.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    println!("{stdout}");
    assert!(
        stdout.contains("11 passed; 0 failed; 0 ignored")
            && stdout
                .contains("test split::test_required_repeat_on_an_optimized_alternative ... ok"),
        "all eleven selected downstream controls must execute: {stdout}"
    );
    std::fs::remove_dir_all(fixture).unwrap();
}

#[test]
fn test_ordinary_optional_downstream_source_owner_and_selected_value() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fixture = std::env::temp_dir().join(format!(
        "adze-ordinary-optional-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(fixture.join("src")).unwrap();
    let manifest = format!(
        r#"[package]
name = "adze-ordinary-optional-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
[dependencies]
adze = {{ path = {:?}, default-features = false, features = ["pure-rust"] }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
"#,
        repository.join("runtime"),
        repository.join("tool"),
        repository.join("ir")
    );
    std::fs::write(fixture.join("Cargo.toml"), manifest).unwrap();
    // Seed the standalone consumer with the reviewed repository's versions.
    std::fs::copy(repository.join("Cargo.lock"), fixture.join("Cargo.lock")).unwrap();
    std::fs::write(
        fixture.join("build.rs"),
        include_str!("fixtures/typed_cst_ordinary_optional/build.rs"),
    )
    .unwrap();
    std::fs::write(
        fixture.join("src/lib.rs"),
        include_str!("fixtures/typed_cst_ordinary_optional/lib.rs"),
    )
    .unwrap();
    // A distinct target avoids nested Cargo locking the parent target.
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("typed-cst-ordinary-optional-consumer");
    let output = std::process::Command::new(env!("CARGO"))
        .args(["test", "--offline", "--manifest-path"])
        .arg(fixture.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", target)
        .output()
        .expect("run actual downstream generated accessor control");
    assert!(
        output.status.success(),
        "downstream fixture retained at {}\nstdout:\n{}\nstderr:\n{}",
        fixture.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    println!("{stdout}");
    assert!(
        stdout.contains("4 passed; 0 failed; 0 ignored"),
        "all four selected downstream controls must execute: {stdout}"
    );
    std::fs::remove_dir_all(fixture).unwrap();
}

#[test]
fn test_generated_occurrence_physical_baseline_1187() {
    use sha2::{Digest, Sha256};
    use std::io::Write;

    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fixture = std::env::temp_dir().join(format!(
        "adze-occurrence-baseline-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(fixture.join("src")).unwrap();
    let manifest = format!(
        r#"[package]
name = "adze-occurrence-baseline-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
[dependencies]
adze = {{ path = {:?}, default-features = false, features = ["pure-rust"] }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
serde_json = {{ version = "1.0", features = ["preserve_order"] }}
sha2 = "0.10"
[dev-dependencies]
serde_json = {{ version = "1.0", features = ["preserve_order"] }}
"#,
        repository.join("runtime"),
        repository.join("tool"),
        repository.join("ir")
    );
    std::fs::write(fixture.join("Cargo.toml"), &manifest).unwrap();
    let repository_lock = std::fs::read(repository.join("Cargo.lock")).unwrap();
    std::fs::write(fixture.join("Cargo.lock"), &repository_lock).unwrap();
    let build_source = include_str!("fixtures/typed_cst_occurrences/build.rs");
    let library_source = include_str!("fixtures/typed_cst_occurrences/lib.rs");
    std::fs::write(fixture.join("build.rs"), build_source).unwrap();
    std::fs::write(fixture.join("src/lib.rs"), library_source).unwrap();

    // Prepare the standalone consumer's lockfile offline for this native host
    // from the reviewed repository lock, then require it unchanged during tests.
    // This unique target also excludes a previous fixture's generated binary.
    let target = fixture.join("target");
    let preparation = std::process::Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--offline",
            "--format-version",
            "1",
            "--filter-platform",
            "host-tuple",
        ])
        .arg("--manifest-path")
        .arg(fixture.join("Cargo.toml"))
        .current_dir(&fixture)
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .expect("prepare the standalone generated fixture lockfile");
    assert!(
        preparation.status.success(),
        "lock preparation failed; fixture retained at {}\nstdout:\n{}\nstderr:\n{}",
        fixture.display(),
        String::from_utf8_lossy(&preparation.stdout),
        String::from_utf8_lossy(&preparation.stderr)
    );
    let prepared_lock = std::fs::read(fixture.join("Cargo.lock")).unwrap();
    let record_path = fixture.join("physical-origin-baseline.json");
    let output = std::process::Command::new(env!("CARGO"))
        .args(["test", "--locked", "--offline", "--manifest-path"])
        .arg(fixture.join("Cargo.toml"))
        .args(["--lib", "--", "--nocapture", "--test-threads=1"])
        .current_dir(&fixture)
        .env("CARGO_TARGET_DIR", &target)
        .env("ADZE_OCCURRENCE_MANIFEST", &record_path)
        .output()
        .expect("execute the real generated physical-origin fixture");

    // Write the receipt directly so the passing parent harness retains it even
    // without --nocapture. Prefix child output so it is not a parent summary.
    // This is a recording, not an expected physical-tree oracle or new gate.
    let mut evidence = Vec::new();
    let receipt = serde_json::json!({
        "repository_commit": std::env::var("GITHUB_SHA").ok(),
        "fixture": fixture,
        "features": ["pure-rust"],
        "preparation_args": [
            "metadata", "--offline", "--format-version", "1",
            "--filter-platform", "host-tuple",
            "--manifest-path", "Cargo.toml",
        ],
        "native_args": [
            "test", "--locked", "--offline", "--manifest-path", "Cargo.toml",
            "--lib", "--", "--nocapture", "--test-threads=1",
        ],
        "native_status": output.status.code(),
        "repository_lock_sha256": format!("{:x}", Sha256::digest(&repository_lock)),
        "prepared_lock_sha256": format!("{:x}", Sha256::digest(&prepared_lock)),
        "manifest_sha256": format!("{:x}", Sha256::digest(manifest.as_bytes())),
        "build_source_sha256": format!("{:x}", Sha256::digest(build_source.as_bytes())),
        "library_source_sha256": format!("{:x}", Sha256::digest(library_source.as_bytes())),
    });
    writeln!(evidence, "ADZE_OCCURRENCE_RECEIPT {receipt}").unwrap();
    let child_stdout = String::from_utf8_lossy(&output.stdout);
    for line in child_stdout.lines() {
        writeln!(evidence, "ADZE_OCCURRENCE_CHILD_STDOUT {line}").unwrap();
    }
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        writeln!(evidence, "ADZE_OCCURRENCE_CHILD_STDERR {line}").unwrap();
    }
    let recorded_bytes = std::fs::read(&record_path).ok();
    if let Some(bytes) = &recorded_bytes {
        writeln!(
            evidence,
            "ADZE_OCCURRENCE_BASELINE_BEGIN sha256={:x} bytes={}",
            Sha256::digest(bytes),
            bytes.len()
        )
        .unwrap();
        for line in String::from_utf8_lossy(bytes).lines() {
            writeln!(evidence, "ADZE_OCCURRENCE_BASELINE {line}").unwrap();
        }
        writeln!(evidence, "ADZE_OCCURRENCE_BASELINE_END").unwrap();
    }
    std::io::stdout().lock().write_all(&evidence).unwrap();
    assert!(
        output.status.success(),
        "native baseline failed with {}; fixture retained at {}",
        output.status,
        fixture.display()
    );
    let expected_tests = [
        "test_explicit_ir_zero_one_several_values_and_spans",
        "test_repeat_projection_zero_one_several_node_ids_order_and_ranges",
        "test_repeat_one_values_and_spans_match_physical_letters",
        "test_repeat_one_projection_one_several_node_ids_order_and_ranges",
        "test_nullable_values_and_spans_match_retained_independent_cases",
        "test_generated_mixed_repeat_and_optional_projection_and_typed_cst",
        "test_record_physical_origins_without_assigning_expected_node_ids",
    ];
    for name in expected_tests {
        let expected = format!("test tests::{name} ... ok");
        assert!(
            child_stdout.lines().any(|line| line == expected),
            "required child test did not pass: {name}"
        );
    }
    assert!(
        child_stdout.contains("test result: ok. 7 passed; 0 failed; 0 ignored;"),
        "all seven child controls must execute and pass"
    );
    assert_eq!(
        std::fs::read(fixture.join("Cargo.lock")).unwrap(),
        prepared_lock,
        "the native run must preserve the prepared lockfile"
    );
    let recorded: serde_json::Value =
        serde_json::from_slice(&recorded_bytes.expect("physical recorder must produce its file"))
            .unwrap();
    assert_eq!(recorded["schema"], "adze.test.physical-origin.v1");
    assert_eq!(recorded["recording_only"], true);
    let cases = recorded["cases"].as_array().unwrap();
    let expected_cases = [
        ("explicit_ir_repeat", "[]"),
        ("explicit_ir_repeat", "[a]"),
        ("explicit_ir_repeat", "[abc]"),
        ("explicit_ir_repeat_one", "[a]"),
        ("explicit_ir_repeat_one", "[abc]"),
        ("annotated_nullable", ""),
        ("annotated_nullable", "1"),
        ("annotated_nullable", "1, 2"),
        ("annotated_nullable", "1,"),
        ("annotated_nullable", "1,, 2"),
        ("annotated_nullable", "1,, 2,"),
        ("generated_repeat_optional", "[]"),
        ("generated_repeat_optional", "[a!?]"),
        ("generated_repeat_optional", "[abc!?]"),
    ];
    assert_eq!(cases.len(), expected_cases.len());
    let origins = recorded["origin_inputs"].as_object().unwrap();
    for field in [
        "annotated_source",
        "repeat_source_ir",
        "repeat_normalized_ir",
        "repeat_one_source_ir",
        "repeat_one_normalized_ir",
        "repeat_optional_normalized_ir",
        "generated_rust",
    ] {
        assert!(origins.contains_key(field), "missing origin input {field}");
    }
    assert!(!origins["generated_rust"].as_array().unwrap().is_empty());
    for name in [
        "explicit_ir_descriptor",
        "repeat_one_descriptor",
        "repeat_optional_descriptor",
        "annotated_descriptor",
    ] {
        let descriptor = recorded[name].as_object().unwrap();
        for field in [
            "route",
            "public_symbols",
            "field_names",
            "schema_revision",
            "facts",
            "projection",
            "decoded_rules",
            "rule_to_production",
        ] {
            assert!(descriptor.contains_key(field), "{name} lacks {field}");
        }
        assert!(!descriptor["decoded_rules"].as_array().unwrap().is_empty());
    }
    for (case, (kind, source)) in cases.iter().zip(expected_cases) {
        assert_eq!(case["case"], kind);
        assert_eq!(case["source"], source);
        for field in ["root", "outcome", "error_count", "diagnostic_count"] {
            assert!(case.get(field).is_some(), "{kind} {source:?} lacks {field}");
        }
        let nodes = case["nodes"].as_array().unwrap();
        assert!(!nodes.is_empty(), "{kind} {source:?} has no physical nodes");
        for node in nodes {
            for field in [
                "id",
                "parent",
                "child_index",
                "grammar_id",
                "visible_id",
                "grammar_name",
                "visible_name",
                "alias_id",
                "text",
                "bytes",
                "points",
            ] {
                assert!(node.get(field).is_some(), "physical node lacks {field}");
            }
            for flag in [
                "named",
                "visible",
                "terminal",
                "extra",
                "error",
                "missing",
                "has_error",
            ] {
                assert!(node["flags"][flag].is_boolean(), "missing node flag {flag}");
            }
            assert_eq!(node["bytes"].as_array().unwrap().len(), 2);
            let points = node["points"].as_array().unwrap();
            assert_eq!(points.len(), 2);
            for point in points {
                assert_eq!(point.as_array().unwrap().len(), 2);
            }
            for edge in node["edges"].as_array().unwrap() {
                for field in ["parent", "child", "child_index", "field_id", "field_name"] {
                    assert!(edge.get(field).is_some(), "physical edge lacks {field}");
                }
            }
        }
    }
    std::fs::remove_dir_all(fixture).unwrap();
}
