//! Execute checked generated starts, retained roots and typed engine controls.
#[test]
fn test_native_start_identity_controls() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let fixture = tempfile::Builder::new()
        .prefix("adze-imported-leaf-")
        .tempdir()
        .unwrap();
    let path = fixture.keep();
    std::fs::create_dir_all(path.join("src")).unwrap();
    let grammar = path.join("grammar.js");
    let generate = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_adze-gen"))
            .current_dir(&path)
            .args(["generate", "--grammar", "grammar.js", "--output", "src"])
            .output()
            .unwrap()
    };
    let source = include_str!("fixtures/native_start_identity/inline.js");
    std::fs::write(&grammar, source).unwrap();
    let output = generate();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let generated = path.join("src/grammar_inline_file/parser_inline_file.rs");
    let original = std::fs::read(&generated).unwrap();
    std::fs::write(&grammar, source.replace("$.prefix]", "42]")).unwrap();
    let refused = generate();
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("inline[1]"),
        "{refused:?}"
    );
    assert_eq!(std::fs::read(&generated).unwrap(), original);
    std::fs::write(&grammar, source).unwrap();
    std::fs::write(
        path.join("inline_build.rs"),
        include_str!("fixtures/native_start_identity/inline_build.rs"),
    )
    .unwrap();
    std::fs::write(
        path.join("src/inline_rules.rs"),
        include_str!("fixtures/native_start_identity/inline_rules.rs"),
    )
    .unwrap();
    let manifest = format!(
        r#"[package]
name = "adze-native-start-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
glr = ["adze/glr"]
selected-trees = ["glr", "adze/ts-compat", "adze/query", "dep:tree-sitter", "dep:tree-sitter-language", "dep:tree-sitter-generate", "dep:cc"]
[dependencies]
adze = {{ path = {:?}, default-features = false }}
tree-sitter = {{ version = "0.25.10", optional = true }}
tree-sitter-language = {{ version = "0.1.7", optional = true }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
serde_json = "1.0"
tree-sitter = {{ version = "0.25.10", optional = true }}
tree-sitter-generate = {{ version = "0.25.10", optional = true }}
cc = {{ version = "1", optional = true }}
"#,
        repository.join("runtime"),
        repository.join("tool"),
        repository.join("ir")
    );
    std::fs::write(path.join("Cargo.toml"), manifest).unwrap();
    std::fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock")).unwrap();
    std::fs::write(
        path.join("build.rs"),
        include_str!("fixtures/native_start_identity/build.rs"),
    )
    .unwrap();
    std::fs::write(
        path.join("src/lib.rs"),
        include_str!("fixtures/native_start_identity/lib.rs"),
    )
    .unwrap();
    std::fs::write(
        path.join("src/declared_extras.rs"),
        include_str!("fixtures/native_start_identity/declared_extras.rs"),
    )
    .unwrap();
    std::fs::write(
        path.join("reference.rs"),
        include_str!("fixtures/native_start_identity/reference.rs"),
    )
    .unwrap();
    std::fs::write(
        path.join("src/selected.rs"),
        include_str!("fixtures/native_start_identity/selected.rs"),
    )
    .unwrap();
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("native-start-identity-consumer");
    for (features, expected_count) in [(None, 21), (Some("glr"), 37), (Some("selected-trees"), 41)]
    {
        let mut command = std::process::Command::new(env!("CARGO"));
        command
            .args(["test", "--offline", "--manifest-path"])
            .arg(path.join("Cargo.toml"))
            .arg("--lib")
            .current_dir(&path)
            .env("CARGO_TARGET_DIR", &target);
        if let Some(features) = features {
            command.args(["--features", features]);
        }
        command.args(["--", "--format", "pretty", "--color", "never"]);
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "fixture retained at {} with features {features:?}\nstdout:\n{stdout}\nstderr:\n{}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        let summary = format!(
            "test result: ok. {expected_count} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
        );
        assert_eq!(
            stdout
                .lines()
                .filter(|line| line.starts_with(&summary))
                .count(),
            1,
            "all generated native identity controls must execute: {stdout}"
        );
        for name in [
            "generated_fields_follow_both_substitutions",
            "inlining_preserves_the_hidden_supertype_and_aliased_tail",
            "file_and_json_use_the_same_physical_sequence",
        ] {
            let expected = format!("test inline_rules::{name} ... ok");
            assert_eq!(
                stdout.lines().filter(|line| *line == expected).count(),
                1,
                "{stdout}"
            );
        }
        for name in [
            "test_lexical_repeat_consumes_one_full_token",
            "test_wrapped_sequences_and_choices_are_one_full_token",
            "test_keyword_boundaries_follow_wrapped_literals_only",
            "test_nested_choice_keeps_both_literal_branches",
            "test_optional_reference_keeps_its_empty_arm_in_either_order",
            "test_imported_literal_named_like_its_rule_preserves_the_choice",
            "test_imported_literal_named_like_its_rule_rejects_an_invalid_suffix",
        ] {
            let expected = format!("test tests::{name} ... ok");
            assert_eq!(
                stdout.lines().filter(|line| *line == expected).count(),
                1,
                "{stdout}"
            );
        }
        for name in [
            "rule_identity::test_streaming_typed_uses_selected_rule",
            "rule_identity::test_streaming_document_uses_selected_rule",
            "rule_identity::test_legacy_documents_keep_the_alias_from_their_own_reduction",
            "candidate_fault::test_other_mode_cannot_hide_an_early_eof",
            "candidate_fault::test_declared_extras_do_not_occupy_parse_stack_slots",
            "candidate_fault::test_declared_trailing_extras_require_contiguous_token_coverage",
            "candidate_fault::test_only_declared_extras_can_disappear",
            "candidate_fault::test_nullable_tail_uses_physical_eof_after_skipped_whitespace",
            "candidate_fault::test_required_token_ending_in_semicolon_is_not_a_separator",
            "candidate_fault::test_completeness_precedes_ranking_and_ambiguity",
            "candidate_fault::test_complete_prefix_preserves_trailing_separator_diagnostic",
            "candidate_fault::test_shifted_newline_prevents_trailing_separator_rewrite",
        ] {
            let expected = format!("test {name} ... ok");
            assert_eq!(
                stdout.lines().filter(|line| *line == expected).count(),
                usize::from(features.is_some()),
                "{stdout}"
            );
        }
        for name in [
            "selected::imported_immediate_token",
            "selected::alias_and_field_identity",
            "selected::selected_sum_grouping",
            "selected::queries_select_aliased_fields_and_the_chosen_grouping",
        ] {
            let expected = format!("test {name} ... ok");
            assert_eq!(
                stdout.lines().filter(|line| *line == expected).count(),
                usize::from(features == Some("selected-trees")),
                "{stdout}"
            );
        }
        println!("features={features:?}\n{stdout}");
    }
    std::fs::remove_dir_all(path).unwrap();
}
