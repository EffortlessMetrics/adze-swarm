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
        let builder = AbiLanguageBuilder::new(&grammar, &baseline);
        builder.try_generate().unwrap();
        builder.try_generate_for_module().unwrap();
        for clear_mode in [false, true] {
            let mut stale = baseline.clone();
            if clear_mode {
                stale.lex_modes[state].external_lex_state = 1;
            } else {
                stale.external_scanner_states[state][1] = false;
            }
            let builder = AbiLanguageBuilder::new(&grammar, &stale);
            for result in [builder.try_generate(), builder.try_generate_for_module()] {
                match result {
                    Ok(_) => admitted.push((fork, clear_mode)),
                    Err(TableGenError::InvalidTable(message)) => assert!(
                        message.contains("boundary")
                            && message.contains(&format!("state {state}"))
                            && message.contains("'end'")
                            && message.contains("slot 1"),
                        "{message}"
                    ),
                    Err(error) => panic!("{error}"),
                }
            }
        }
    }
    assert!(
        admitted.is_empty(),
        "admitted stale reductions (fork, disabled mode): {admitted:?}"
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
        .args(["test", "--offline", "--manifest-path"])
        .arg(path.join("Cargo.toml"))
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
    assert!(
        stdout.contains("7 passed; 0 failed; 0 ignored")
            && stdout.contains(
                "test tests::external_lookahead_enables_a_reduction_before_the_shift ... ok"
            ),
        "all seven native controls must execute: {stdout}"
    );
    println!("{stdout}");
    std::fs::remove_dir_all(path)?;
    Ok(())
}
