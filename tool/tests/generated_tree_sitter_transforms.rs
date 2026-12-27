//! Run generated fallible leaves outside workspace feature unification.
#[test]
fn generated_tree_sitter_transforms() -> anyhow::Result<()> {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("tool belongs to repository");
    let dir = tempfile::Builder::new()
        .prefix("adze-ts-transform-")
        .tempdir()?;
    std::fs::create_dir(dir.path().join("src"))?;
    std::fs::write(
        dir.path().join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-ts-transform-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
standard = ["adze/tree-sitter-standard"]
c2rust = ["adze/tree-sitter-c2rust"]
[dependencies]
adze = {{ path = {:?}, default-features = false }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
tree-sitter-generate = "0.25"
tree-sitter = "0.25"
cc = "1"
"#,
            repo.join("runtime"),
            repo.join("tool"),
        ),
    )?;
    std::fs::copy(repo.join("Cargo.lock"), dir.path().join("Cargo.lock"))?;
    std::fs::write(
        dir.path().join("build.rs"),
        r##"fn main() {
    adze_tool::build_parsers(std::path::Path::new("src/lib.rs"));
    // An independent provider in the same crate uses source_file as a
    // semantic node. Its single-child arm even looks like an Adze wrapper.
    let source = r#"{
        "name": "independent",
        "extras": [{"type":"PATTERN","value":" +"},{"type":"SYMBOL","name":"comment"}],
        "rules": {
            "source_file": {"type":"CHOICE","members":[
                {"type":"SEQ","members":[
                    {"type":"FIELD","name":"left","content":{"type":"SYMBOL","name":"Word"}},
                    {"type":"FIELD","name":"right","content":{"type":"SYMBOL","name":"Word"}}
                ]},
                {"type":"FIELD","name":"left","content":{"type":"SYMBOL","name":"NativePair"}},
                {"type":"SYMBOL","name":"Value_Number"},
                {"type":"SEQ","members":[
                    {"type":"FIELD","name":"0","content":{"type":"STRING","value":"x"}},
                    {"type":"FIELD","name":"1","content":{"type":"STRING","value":"y"}}
                ]}
            ]},
            "comment": {"type":"PATTERN","value":"[#][a-z]+"},
            "Value_Number": {"type":"SEQ","members":[
                {"type":"STRING","value":"@"},
                {"type":"FIELD","name":"value","content":{"type":"SYMBOL","name":"Word"}}
            ]},
            "Word": {"type":"PATTERN","value":"[0-9]+"},
            "NativePair": {"type":"STRING","value":"solo"}
        }
    }"#;
    let (_, c) = tree_sitter_generate::generate_parser_for_grammar(source, Some((0, 1, 0))).unwrap();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::create_dir_all(out.join("tree_sitter")).unwrap();
    std::fs::write(out.join("tree_sitter/parser.h"), tree_sitter::PARSER_HEADER).unwrap();
    std::fs::write(out.join("independent.c"), c).unwrap();
    cc::Build::new().include(&out).file(out.join("independent.c")).compile("independent");
}"##,
    )?;
    std::fs::write(
        dir.path().join("src/lib.rs"),
        concat!(
            include_str!("fixtures/tree_sitter_transforms/lib.rs"),
            "\n",
            include_str!("fixtures/shared_field_cases.rs"),
            "\ninclude!(\"native.rs\");\n"
        ),
    )?;
    std::fs::write(
        dir.path().join("src/native.rs"),
        include_str!("fixtures/tree_sitter_transforms/native.rs"),
    )?;

    // Share build dependencies with the other downstream build-script test.
    // Each consumer is an independent Cargo project.
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repo.join("target"));
    let target = std::path::absolute(target)?.join("build-script-error-consumer");
    for backend in ["standard", "c2rust"] {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(dir.path())
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .env_remove("CARGO_FEATURE_PURE_RUST")
            .env_remove("ADZE_USE_PURE_RUST")
            .args([
                "test",
                "--offline",
                "--lib",
                "--no-default-features",
                "--features",
                backend,
            ])
            .args([
                "--",
                "--format",
                "pretty",
                "--color",
                "never",
                "--test-threads=1",
                "--nocapture",
            ])
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        println!("{backend}\n{stdout}");
        assert!(output.status.success(), "{backend}: {stdout}\n{stderr}");
        assert!(
            stdout.contains(
                "test result: ok. 27 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
            ),
            "{backend}: {stdout}"
        );
        for case in [
            "exact_value",
            "conversion_refusal",
            "syntax_refusal",
            "same_label_prefix_uses_the_suffix",
            "tuple_prefix_uses_the_suffix",
            "suffix_alias_requires_the_whole_arm",
            "explicit_label_can_repeat_a_rust_identifier",
            "repeated_matchers_have_positional_helpers_in_both_orders",
            "alias_cannot_supply_a_mandatory_field_before_an_optional_reference",
            "reference_does_not_occupy_a_helper_name",
            "optional_matcher_spans_advance_past_named_extras",
            "enum_and_hidden_roots",
            "root_contract",
            "tuple_labels_and_skips",
            "anonymous_leaves",
            "nested_left_associative_conversions",
            "lexical_newtype",
            "container_newtype",
            "transformed_reference",
            "native_source_file",
            "native_numeric_tuple",
            "native_named_extra",
            "native_regex_enum",
            "native_indistinguishable_arms",
            "native_named_wrapper",
        ]
        .into_iter()
        .map(|case| format!("tests::{case}"))
        .chain([
            "shared_field_tests::vector_retains_its_disjoint_helper".into(),
            "shared_field_tests::absent_optional_does_not_convert_the_later_field".into(),
        ]) {
            let line = format!("test {case} ... ok");
            assert_eq!(
                stdout.lines().filter(|l| *l == line).count(),
                1,
                "{backend}: {stdout}"
            );
        }
    }
    Ok(())
}
