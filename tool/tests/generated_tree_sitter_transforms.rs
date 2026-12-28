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
                {"type":"SYMBOL","name":"Words"},
                {"type":"SEQ","members":[
                    {"type":"SYMBOL","name":"source_file_Number"},
                    {"type":"STRING","value":";"}
                ]},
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
            "source_file_Number": {"type":"SEQ","members":[
                {"type":"STRING","value":"%"},
                {"type":"FIELD","name":"value","content":{"type":"SYMBOL","name":"Word"}}
            ]},
            "Words": {"type":"SEQ","members":[
                {"type":"STRING","value":"w"},
                {"type":"FIELD","name":"word_vec_element","content":{"type":"SYMBOL","name":"Word"}},
                {"type":"SYMBOL","name":"Word"}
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
            include_str!("fixtures/inline_shape_cases.rs"),
            "\n",
            include_str!("fixtures/field_label_cases.rs"),
            "\n",
            include_str!("fixtures/source_file_root_cases.rs"),
            "\n",
            include_str!("fixtures/typed_shape_cases.rs"),
            "\n",
            include_str!("fixtures/optional_list_cases.rs"),
            "\n",
            include_str!("fixtures/shared_token_cases.rs"),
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
                "test result: ok. 51 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
            ),
            "{backend}: {stdout}"
        );
        for case in [
            "exact_value",
            "conversion_refusal",
            "syntax_refusal",
            "same_label_prefix_uses_the_suffix",
            "tuple_prefix_uses_the_suffix",
            "enum_and_hidden_roots",
            "root_contract",
            "tuple_labels_and_skips",
            "anonymous_leaves",
            "nested_left_associative_conversions",
            "optional_and_repeated_precedence_tokens",
            "one_named_rule_field_keeps_its_variant",
            "variants_of_one_length_need_no_token_of_their_own",
            "lexical_newtype",
            "container_newtype",
            "transformed_reference",
            "native_source_file",
            "native_source_file_around_an_enum_of_that_name",
            "native_numeric_tuple",
            "native_named_extra",
            "native_regex_enum",
            "native_indistinguishable_arms",
            "native_named_wrapper",
            "named_groups_and_ascii_classes",
        ]
        .map(|case| format!("tests::{case}"))
        .into_iter()
        .chain(
            ["a_variant_without_a_token_is_found_by_its_parts"]
                .map(|case| format!("inline_shape_tests::{case}")),
        )
        .chain(
            [
                "absent_references_leave_the_later_field_alone",
                "optional_operators_keep_their_own_matchers",
                "a_present_hidden_part_keeps_its_value",
                "reference_does_not_occupy_a_helper_name",
                "suffix_alias_requires_the_whole_arm",
                "explicit_label_can_repeat_a_rust_identifier",
                "repeated_matchers_have_positional_helpers_in_both_orders",
                "absent_optional_spans_start_after_the_last_extra",
                "vector_retains_its_disjoint_helper",
                "absent_optional_does_not_convert_the_later_field",
                "a_short_operator_keeps_its_value_and_span",
                "an_absent_list_leaves_a_later_token_with_its_label_alone",
                "a_short_operator_separates_two_fields_with_one_label",
            ]
            .map(|case| format!("label_tests::{case}")),
        )
        .chain(
            [
                "a_struct_named_source_file_keeps_its_value",
                "an_enum_named_source_file_keeps_its_variant",
            ]
            .map(|case| format!("source_file_tests::{case}")),
        )
        .chain(
            [
                "a_struct_keeps_the_elements_of_an_optional_list",
                "a_variant_keeps_the_elements_of_an_optional_list",
            ]
            .map(|case| format!("optional_list_tests::{case}")),
        )
        .chain(
            [
                "a_token_type_does_not_hide_the_variant_around_it",
                "a_raw_container_is_still_a_container",
                "raw_names_keep_their_values",
                "a_variant_can_hold_only_a_list",
                "a_sole_reference_is_not_the_start_of_a_longer_variant",
            ]
            .map(|case| format!("shape_tests::{case}")),
        )
        .chain(
            [
                "a_type_in_the_deciding_slot_keeps_its_siblings_apart",
                "the_keyword_pattern_can_lead_other_variants",
                "the_pattern_used_first_wins_a_tie_on_every_backend",
                "two_equal_tokens_can_precede_the_deciding_one",
            ]
            .map(|case| format!("shared_token_tests::{case}")),
        ) {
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
