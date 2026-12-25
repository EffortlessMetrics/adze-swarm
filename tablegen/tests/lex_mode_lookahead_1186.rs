//! Execute shared-mode overlap through generated lexer, native CST and driver.

#[test]
fn both_writers_bind_the_reduction_to_its_external_slot() {
    use adze_glr_core::{Action, FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;
    use adze_tablegen::{AbiLanguageBuilder, TableGenError};
    let grammar = GrammarBuilder::new("boundary")
        .token("a", "a")
        .external("unused")
        .external("end")
        .rule("root", vec!["prefix", "end"])
        .rule("prefix", vec!["a"])
        .start("root")
        .build();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let good = build_lr1_automaton(&grammar, &sets).unwrap();
    let column = good.symbol_to_index[&grammar.externals[1].symbol_id];
    let state = good
        .action_table
        .iter()
        .position(|row| matches!(row[column].as_slice(), [Action::Reduce(_)]))
        .unwrap();
    let mut admitted = vec![];
    for fork in [false, true] {
        let mut baseline = good.clone();
        if fork {
            baseline.action_table[state][column] =
                vec![Action::Fork(good.action_table[state][column].clone())];
        }
        for snapshot in ["full", "declarations only", "absent"] {
            let mut table = baseline.clone();
            match snapshot {
                "declarations only" => table.grammar.rules.clear(),
                "absent" => table.grammar = Default::default(),
                _ => {}
            }
            let builder = AbiLanguageBuilder::new(&grammar, &table);
            builder.try_generate().unwrap();
            builder.try_generate_for_module().unwrap();
            // A missing count cannot turn a syntax table into a
            // declaration-only builder, even without a rule snapshot.
            let mut stale = table.clone();
            stale.external_token_count = 0;
            let builder = AbiLanguageBuilder::new(&grammar, &stale);
            for result in [builder.try_generate(), builder.try_generate_for_module()] {
                match result {
                    Ok(_) => admitted.push((fork, snapshot, "missing scanner count")),
                    Err(TableGenError::InvalidTable(message)) => {
                        assert!(
                            message.contains("boundary") && message.contains("external"),
                            "{message}"
                        );
                    }
                    Err(error) => panic!("{error}"),
                }
            }
            // The emitter may receive packed actions independently. A
            // valid reduction in the wrong column changes the scanner
            // contract without changing any slot in the unpacked grid.
            let mut packed = adze_tablegen::compress::TableCompressor::new()
                .compress(
                    &good,
                    &adze_tablegen::collect_token_indices(&grammar, &good),
                    adze_tablegen::eof_accepts_or_reduces(&good),
                )
                .unwrap();
            let builder = AbiLanguageBuilder::new(&grammar, &table).with_compressed_tables(&packed);
            builder.try_generate().unwrap();
            builder.try_generate_for_module().unwrap();
            let actions = &mut packed.action_table;
            let first = usize::from(actions.row_offsets[state]);
            let limit = usize::from(actions.row_offsets[state + 1]);
            let entry = actions.data[first..limit]
                .iter_mut()
                .find(|e| usize::from(e.symbol) == column)
                .unwrap();
            assert!(matches!(entry.action, Action::Reduce(_)));
            entry.symbol =
                u16::try_from(good.symbol_to_index[&grammar.externals[0].symbol_id]).unwrap();
            let builder = AbiLanguageBuilder::new(&grammar, &table).with_compressed_tables(&packed);
            for result in [builder.try_generate(), builder.try_generate_for_module()] {
                match result {
                    Ok(_) => admitted.push((fork, snapshot, "misplaced packed reduction")),
                    Err(TableGenError::InvalidTable(message)) => assert!(
                        message.contains("boundary")
                            && message.contains(&format!("state {state}"))
                            && message.contains("compressed actions"),
                        "{message}"
                    ),
                    Err(error) => panic!("{error}"),
                }
            }
            for (case, mode, mask, diagnostic) in [
                ("missing mode", 0, [false, true], "'end'"),
                ("missing mask", 2, [false, false], "'end'"),
                ("surplus mode", 3, [false, true], "'unused'"),
                ("surplus mask", 2, [true, true], "'unused'"),
                ("both surplus", 3, [true, true], "'unused'"),
                ("padding", 6, [false, true], "undeclared"),
            ] {
                let mut stale = table.clone();
                stale.lex_modes[state].external_lex_state = mode;
                stale.external_scanner_states[state] = mask.to_vec();
                let builder = AbiLanguageBuilder::new(&grammar, &stale);
                for result in [builder.try_generate(), builder.try_generate_for_module()] {
                    match result {
                        Ok(_) => admitted.push((fork, snapshot, case)),
                        Err(TableGenError::InvalidTable(message)) => assert!(
                            message.contains("boundary")
                                && message.contains(&format!("state {state}"))
                                && message.contains(diagnostic)
                                && message.contains("slot"),
                            "{case}: {message}"
                        ),
                        Err(error) => panic!("{error}"),
                    }
                }
            }
        }
    }
    assert!(
        admitted.is_empty(),
        "admitted stale reductions (fork, snapshot, case): {admitted:?}"
    );
}

#[test]
fn test_generated_native_modes_preserve_state_specific_lookahead()
-> Result<(), Box<dyn std::error::Error>> {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "adze-mode-lookahead-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&path)?;
    std::fs::create_dir(path.join("src"))?;
    let manifest = format!(
        r#"[package]
name = "adze-mode-lookahead-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
[dependencies]
adze = {{ path = {:?}, default-features = false, features = ["glr"] }}
adze-ir = {{ path = {:?} }}
adze-glr-core = {{ path = {:?} }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
"#,
        repository.join("runtime"),
        repository.join("ir"),
        repository.join("glr-core"),
        repository.join("tool"),
        repository.join("ir")
    );
    std::fs::write(path.join("Cargo.toml"), manifest)?;
    std::fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock"))?;
    std::fs::write(
        path.join("grammar.rs"),
        include_str!("fixtures/lex_mode_lookahead/grammar.rs"),
    )?;
    std::fs::write(
        path.join("external_grammar.rs"),
        include_str!("fixtures/lex_mode_lookahead/external_grammar.rs"),
    )?;
    std::fs::write(
        path.join("build.rs"),
        include_str!("fixtures/lex_mode_lookahead/build.rs"),
    )?;
    std::fs::write(
        path.join("src/lib.rs"),
        include_str!("fixtures/lex_mode_lookahead/lib.rs"),
    )?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("native-mode-lookahead-consumer");
    let output = std::process::Command::new(env!("CARGO"))
        .args(["test", "--offline", "--lib", "--manifest-path"])
        .arg(path.join("Cargo.toml"))
        .args(["--", "--format", "pretty"])
        .current_dir(&path)
        .env("CARGO_TARGET_DIR", target)
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "fixture retained at {}\nstdout:\n{stdout}\nstderr:\n{}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let cases = [
        "external_lookahead_enables_a_reduction_before_the_shift",
        "native_external_first_grammar_keeps_distinct_columns_and_masks",
        "test_canonical_and_abi_modes_separate_distinct_usable_lookahead",
        "test_emitted_mode_does_not_leak_overlapping_reduction_token",
        "test_native_and_document_overlap_keep_numeric_shift_value",
        "test_reduction_only_word_lookahead_remains_usable",
        "test_streaming_driver_executes_generated_abi_modes",
    ];
    for case in cases {
        let record = format!("test tests::{case} ... ok");
        assert_eq!(
            stdout.lines().filter(|line| *line == record).count(),
            1,
            "{stdout}"
        );
    }
    assert!(
        stdout.contains(&format!(
            "test result: ok. {} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;",
            cases.len()
        )),
        "all native controls must execute: {stdout}"
    );
    println!("{stdout}");
    std::fs::remove_dir_all(path)?;
    Ok(())
}
