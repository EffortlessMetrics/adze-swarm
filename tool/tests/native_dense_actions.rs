//! Exercise the actual generated module in a separately compiled consumer (#1060).
#[test]
fn generated_rule_indexed_actions() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let project = tempfile::Builder::new()
        .prefix("adze-dense-")
        .tempdir()
        .unwrap();
    let dir = project.path();
    std::fs::create_dir(dir.join("src")).unwrap();
    let manifest = format!(
        r#"[package]
name = "adze-dense-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
glr = ["adze/glr"]
query = ["adze/query"]
observe = ["adze/runtime-e2e"]
[dependencies]
adze = {{ path = {:?}, default-features = false }}
adze-ir = {{ path = {:?} }}
adze-glr-core = {{ path = {:?} }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
serde_json = "1"
"#,
        root.join("runtime"),
        root.join("ir"),
        root.join("glr-core"),
        root.join("tool"),
        root.join("ir")
    );
    std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    std::fs::copy(root.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    std::fs::write(
        dir.join("build.rs"),
        include_str!("fixtures/native_dense_actions/build.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/lib.rs"),
        include_str!("fixtures/native_dense_actions/lib.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/field_labels.rs"),
        include_str!("fixtures/field_label_cases.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/source_file_root.rs"),
        include_str!("fixtures/source_file_root_cases.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/optional_lists.rs"),
        include_str!("fixtures/optional_list_cases.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/words.rs"),
        include_str!("fixtures/word_cases.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/optional_elements.rs"),
        include_str!("fixtures/native_dense_actions/optional_elements.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/typed_shapes.rs"),
        include_str!("fixtures/typed_shape_cases.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/shared_patterns.rs"),
        include_str!("fixtures/native_dense_actions/shared_patterns.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/alternatives.rs"),
        include_str!("fixtures/native_dense_actions/alternatives.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/constructor_shapes.rs"),
        include_str!("fixtures/native_dense_actions/constructor_shapes.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/mixed.rs"),
        include_str!("fixtures/native_dense_actions/mixed.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/mixed_terminals.rs"),
        include_str!("fixtures/native_dense_actions/mixed_terminals.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/visibility.rs"),
        include_str!("fixtures/native_dense_actions/visibility.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/sequence.rs"),
        include_str!("fixtures/native_dense_actions/sequence.rs"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/accessor_names.rs"),
        include_str!("fixtures/native_dense_actions/accessor_names.rs"),
    )
    .unwrap();
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
        .join("native-dense-actions-consumer");
    for glr in [false, true] {
        let mut command = std::process::Command::new(env!("CARGO"));
        command
            .current_dir(dir)
            .env("CARGO_TARGET_DIR", &target)
            .args(["test", "--offline", "--lib"]);
        if glr {
            command.args(["--features", "glr"]);
        }
        let output = command.output().unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        println!("native indexed consumer, glr={glr}\n{log}");
        assert!(
            output.status.success(),
            "glr={glr}\n{log}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut cases = vec![
            "typed_shapes::shape_tests::a_token_type_does_not_hide_the_variant_around_it",
            "typed_shapes::shape_tests::a_raw_container_is_still_a_container",
            "typed_shapes::shape_tests::raw_names_keep_their_values",
            "typed_shapes::shape_tests::a_variant_can_hold_only_a_list",
            "typed_shapes::shape_tests::a_sole_reference_is_not_the_start_of_a_longer_variant",
            "typed_shapes::shape_tests::a_tuple_can_hold_only_a_list_of_tokens",
            "optional_list_cases::a_document_gives_the_same_optional_lists",
            "optional_list_cases::an_absent_list_leaves_the_fields_of_its_siblings_available",
            "optional_list_cases::optional_list_tests::a_struct_keeps_the_elements_of_an_optional_list",
            "optional_list_cases::optional_list_tests::a_variant_keeps_the_elements_of_an_optional_list",
            "words::word_tests::in_a_tuple_variant",
            "words::word_tests::on_a_variant",
            "words::word_tests::in_a_scored_variant",
            "words::word_tests::in_a_tuple_struct",
            "words::word_tests::a_word_keeps_its_value",
            "optional_elements::a_present_optional_element_keeps_its_parts",
            "optional_elements::a_present_optional_element_keeps_its_span",
            "source_file_root::source_file_tests::a_struct_named_source_file_keeps_its_value",
            "source_file_root::source_file_tests::an_enum_named_source_file_keeps_its_variant",
            "source_file_root::source_file_tests::the_document_gives_the_same_value",
            "field_labels::label_tests::absent_references_leave_the_later_field_alone",
            "field_labels::label_tests::optional_operators_keep_their_own_matchers",
            "field_labels::label_tests::a_present_hidden_part_keeps_its_value",
            "field_labels::label_tests::reference_does_not_occupy_a_helper_name",
            "field_labels::label_tests::suffix_alias_requires_the_whole_arm",
            "field_labels::label_tests::explicit_label_can_repeat_a_rust_identifier",
            "field_labels::label_tests::repeated_matchers_have_positional_helpers_in_both_orders",
            "field_labels::label_tests::absent_optional_spans_start_after_the_last_extra",
            "field_labels::label_tests::a_short_operator_keeps_its_value_and_span",
            "field_labels::label_tests::an_absent_list_leaves_a_later_token_with_its_label_alone",
            "field_labels::label_tests::a_short_operator_separates_two_fields_with_one_label",
            "field_labels::label_tests::vector_retains_its_disjoint_helper",
            "field_labels::label_tests::absent_optional_does_not_convert_the_later_field",
            "shared_patterns::a_later_operator_selects_the_constructor",
            "shared_patterns::only_the_selected_converter_runs",
            "shared_patterns::a_pattern_alone_competes_with_longer_forms",
            "shared_patterns::tokens_stay_apart_where_the_next_one_does_not_decide",
            "shared_patterns::one_token_never_changes_which_token_wins",
            "shared_patterns::one_type_after_a_list_needs_glr",
            "shared_patterns::a_written_out_empty_list_needs_no_feature",
            "alternatives::selected_operators_and_conversions",
            "alternatives::literal_and_pattern_slots_are_jointly_discriminating",
            "alternatives::indistinguishable_constructors_do_not_run_converters",
            "constructor_shapes::lists_do_not_hide_the_delimiters_around_them",
            "constructor_shapes::optional_and_repeated_parts_keep_their_constructor",
            "constructor_shapes::precedence_keeps_optional_and_repeated_tokens",
            "constructor_shapes::one_named_field_keeps_its_constructor",
            "constructor_shapes::a_trailing_absence_does_not_extend_the_span",
            "constructor_shapes::a_list_ends_with_its_last_element_or_separator",
            "constructor_shapes::the_only_named_field_of_a_variant_can_be_absent",
            "constructor_shapes::a_sole_tuple_field_of_tokens_can_be_absent_or_repeated",
            "constructor_shapes::a_list_without_a_label_leaves_the_node_usable",
            "constructor_shapes::a_child_whose_only_part_is_absent_can_be_cast",
            "constructor_shapes::a_final_separator_ends_a_list_after_an_absent_suffix",
            "constructor_shapes::a_present_optional_field_survives_an_unnamed_operator_before_it",
            "constructor_shapes::variants_of_one_length_need_no_token_of_their_own",
            "test_ranked_single_fields_compete_at_the_completed_rule",
            "test_later_suffix_distinguishes_equal_wrappers_without_an_early_reduction",
            "test_list_starters_cannot_erase_an_unrelated_reduction",
            "test_public_zero_is_distinct_from_the_eof_column",
            "test_mixed_scanner_uses_the_required_token_once",
            "test_normalized_field_and_alias_select_the_original_tail",
            "sequence::test_generated_sequence_field_targets_and_accessors",
            "accessor_fields::keyword_and_constructor_fields_have_typed_accessors",
            "visibility::hidden_field_has_concrete_handles",
            "visibility::hidden_owner_requires_exact_alternatives",
            "visibility::stale_subtype_facts_and_alternatives_do_not_select_nominal_fields",
            "visibility::repeated_supertypes_preserve_occurrences",
            "visibility::normalized_supertype_fields_preserve_cardinality",
            "visibility::hoisted_binding_keeps_the_inner_slot",
            "visibility::external_subtype_keeps_ordinary_sibling_handles",
            "visibility::compound_declaration_keeps_its_nominal_edge_and_sibling",
            "visibility::normalized_alternatives_keep_nominal_fields_and_siblings",
            "test_mixed_field_bindings",
            "test_mixed_field_rejections",
            "test_mixed_lexical_selection",
            "test_mixed_shared_terminal",
            "test_mixed_ambiguous_binding",
            "test_mixed_reference_and_direct",
            "test_mixed_terminal_identity",
            "test_mixed_quoted_and_hidden_names",
            "test_mixed_interned_literal",
            "test_mixed_lexical_tie_keeps_selected_pattern",
            "test_lr_stateless_scanner_extra_skips_in_both_layouts",
            "test_lr_external_terminals_are_action_columns",
            "test_raw_lr_expected_symbols_exclude_extras_and_gotos",
            "test_declared_external_extra_keeps_its_state_zero_loop",
            "test_shadowed_scanner_keeps_one_visible_item_rule",
            "test_declared_nonterminal_extra_is_not_a_goto_overwrite",
            "test_real_dense_rule_indexed_actions",
            "test_dense_and_compressed_generated_semantics",
            "test_shared_alias_preserves_typed_selection",
            "test_dense_record_retains_optional_and_repeated_fields",
            "test_generated_identity_requires_total_rule_map",
            "test_dense_malformed_records_do_not_dispatch",
            "test_mixed_requires_both_sections",
        ];
        if glr {
            cases.push("test_empty_list_reduction_is_needed_for_the_required_tail");
            cases.push("test_streaming_preserves_public_zero_in_both_layouts");
            cases.push("test_uncompressed_conflict_keeps_every_branch");
        } else {
            cases.push("visibility::direct_tag_selects_the_ordinary_alternative");
        }
        let count = cases.len();
        for case in cases {
            assert_eq!(
                log.lines()
                    .filter(|l| *l == format!("test {case} ... ok"))
                    .count(),
                1,
                "glr={glr}\n{log}"
            );
        }
        assert!(
            log.contains(&format!(
                "test result: ok. {count} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
            )),
            "glr={glr}\n{log}"
        );
    }
    // Keep both original feature sets intact. Compile the named-field query
    // against the generated document in a separate, explicitly selected run.
    let queries = [
        "optional_list_cases::an_absent_list_leaves_the_fields_of_its_siblings_available",
        "sequence::test_checked_query_preserves_bound_sequence_targets",
        "test_mixed_field_query",
        "visibility::query_returns_concrete_subtype",
    ];
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", &target)
        .args([
            "test",
            "--offline",
            "--lib",
            "--features",
            "query",
            "--",
            "--exact",
        ])
        .args(queries)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stdout);
    println!("native indexed consumer, query=true\n{log}");
    assert!(
        output.status.success()
            && queries.iter().all(|case| log
                .lines()
                .filter(|l| *l == format!("test {case} ... ok"))
                .count()
                == 1)
            && log.contains("test result: ok. 4 passed; 0 failed; 0 ignored;"),
        "{log}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let queries = [
        "optional_list_cases::an_absent_list_leaves_the_fields_of_its_siblings_available",
        "visibility::query_returns_concrete_subtype",
    ];
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", &target)
        .args([
            "test",
            "--offline",
            "--lib",
            "--features",
            "query,glr",
            "--",
            "--exact",
        ])
        .args(queries)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stdout);
    println!("native indexed consumer, query=true glr=true\n{log}");
    assert!(
        output.status.success()
            && queries.iter().all(|case| log
                .lines()
                .any(|line| line == format!("test {case} ... ok")))
            && log.contains("test result: ok. 2 passed; 0 failed; 0 ignored;"),
        "{log}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // The default, GLR and query consumers above keep their original
    // features. Observe only this test in two additional opt-in runs.
    let case = "alternatives::selected_operators_and_conversions";
    for profile in ["observe", "observe,glr"] {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(dir)
            .env("CARGO_TARGET_DIR", &target)
            .args([
                "test",
                "--offline",
                "--lib",
                "--features",
                profile,
                "--",
                "--exact",
                case,
            ])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        println!("native indexed consumer, engine observation {profile}\n{log}");
        assert!(
            output.status.success()
                && log
                    .lines()
                    .filter(|line| *line == format!("test {case} ... ok"))
                    .count()
                    == 1
                && log.contains("test result: ok. 1 passed; 0 failed; 0 ignored;"),
            "{log}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
