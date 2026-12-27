//! Public compiler entry points on a normal Rust test thread stack (#1059).
use adze_glr_core::{FirstFollowSets, GLRError};
use adze_ir::{Grammar, GrammarError, Symbol, SymbolId, builder::GrammarBuilder};
use adze_tool::pure_rust_builder::{BuildOptions, build_parser};

const SEQUENCES: usize = 4096;
const REPEATS: usize = 8192;

fn test_stack(check: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

fn nested(depth: usize, wrap: fn(Symbol) -> Symbol) -> (Grammar, SymbolId, SymbolId) {
    let mut g = GrammarBuilder::new("nested")
        .token("word", "x")
        .rule("source_file", vec!["word"])
        .start("source_file")
        .try_build()
        .unwrap();
    let owner = g.explicit_start_symbol().unwrap();
    let token = g.find_symbol_by_name("word").unwrap();
    let symbol = &mut g.rules.get_mut(&owner).unwrap()[0].rhs[0];
    *symbol = (0..depth).fold(symbol.clone(), |s, _| wrap(s));
    (g, owner, token)
}

fn sequence(s: Symbol) -> Symbol {
    Symbol::Sequence(vec![s])
}

fn repeat(s: Symbol) -> Symbol {
    Symbol::RepeatOne(Box::new(s))
}

// Check the whole path without asking Debug or PartialEq to recurse through it.
fn unchanged(g: &Grammar, owner: SymbolId, token: SymbolId, depth: usize, repeated: bool) {
    assert_eq!(g.all_rules().count(), 1);
    let [item] = g.rules[&owner][0].rhs.as_slice() else {
        panic!("original rule shape changed");
    };
    let mut symbol = item;
    for _ in 0..depth {
        symbol = match symbol {
            Symbol::Sequence(items) if !repeated && items.len() == 1 => &items[0],
            Symbol::RepeatOne(item) if repeated => item,
            _ => panic!("original nesting changed"),
        };
    }
    assert!(matches!(symbol, Symbol::Terminal(id) if *id == token));
}

#[test]
fn singleton_sequences_preserve_the_rule_and_first_follow_sets() {
    test_stack(|| {
        let (mut g, owner, token) = nested(SEQUENCES, sequence);
        g.validate().unwrap();
        let borrowed = FirstFollowSets::compute(&g).unwrap();
        unchanged(&g, owner, token, SEQUENCES, false);
        let direct = g.clone().try_normalize().unwrap();
        let in_place = FirstFollowSets::compute_normalized(&mut g).unwrap();
        assert_eq!(direct, g.rules[&owner]);
        assert_eq!(direct.len(), 1);
        assert_eq!(direct[0].rhs, [Symbol::Terminal(token)]);
        for sets in [borrowed, in_place] {
            assert!(sets.first(owner).unwrap().contains(usize::from(token.0)));
            assert!(sets.follow(owner).unwrap().contains(0));
            assert!(!sets.is_nullable(owner));
        }
    });
}

#[test]
fn exponential_demand_preserves_the_input_and_returns_the_typed_error() {
    test_stack(|| {
        let (mut g, owner, token) = nested(REPEATS, repeat);
        assert!(matches!(
            g.try_normalize(),
            Err(GrammarError::SymbolSpaceExhausted)
        ));
        unchanged(&g, owner, token, REPEATS, true);
        assert!(matches!(
            FirstFollowSets::compute(&g),
            Err(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
        ));
        assert!(matches!(
            FirstFollowSets::compute_normalized(&mut g),
            Err(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
        ));
        unchanged(&g, owner, token, REPEATS, true);
        g.drop_iterative();
    });
}

#[test]
fn builder_requires_normalization_and_keeps_a_working_parser_on_refusal() {
    test_stack(|| {
        let directory = tempfile::tempdir().unwrap();
        for compress_tables in [false, true] {
            let options = || BuildOptions {
                out_dir: directory.path().display().to_string(),
                emit_artifacts: false,
                compress_tables,
            };
            let original = build_parser(nested(0, sequence).0, options()).unwrap();
            let saved = std::fs::read(&original.parser_path).unwrap();
            assert!(!saved.is_empty());
            let (mut g, _, _) = nested(SEQUENCES, sequence);
            let error = build_parser(g.clone(), options()).unwrap_err();
            assert!(error.to_string().contains("Grammar::try_normalize"));
            assert!(error.to_string().contains("nested"));
            assert!(
                matches!(
                    error.downcast_ref::<GLRError>(),
                    Some(GLRError::ComplexSymbolsNotNormalized { .. })
                ),
                "{error:#}"
            );
            assert_eq!(std::fs::read(&original.parser_path).unwrap(), saved);
            let error = build_parser(nested(REPEATS, repeat).0, options()).unwrap_err();
            assert!(
                matches!(
                    error.downcast_ref::<GLRError>(),
                    Some(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
                ),
                "{error:#}"
            );
            assert_eq!(std::fs::read(&original.parser_path).unwrap(), saved);
            g.try_normalize().unwrap();
            let repaired = build_parser(g, options()).unwrap();
            assert_eq!(repaired.node_types_json, original.node_types_json);
            assert_eq!(repaired.parser_path, original.parser_path);
            assert_eq!(std::fs::read(&repaired.parser_path).unwrap(), saved);
        }
    });
}

#[test]
fn larger_than_recursive_drop_reaches_both_table_builders_and_native_generation() {
    use adze_glr_core::{build_lr1_automaton, lib_v2::build_lr1_automaton_v2};
    test_stack(|| {
        const DEPTH: usize = 32_768;
        let (mut g, owner, token) = nested(DEPTH, sequence);
        let sets = FirstFollowSets::compute(&g).unwrap();
        unchanged(&g, owner, token, DEPTH, false);
        for build in [build_lr1_automaton, build_lr1_automaton_v2] {
            assert!(matches!(
                build(&g, &sets),
                Err(GLRError::ComplexSymbolsNotNormalized { .. })
            ));
        }
        let directory = tempfile::tempdir().unwrap();
        let options = || BuildOptions {
            out_dir: directory.path().display().to_string(),
            compress_tables: true,
            emit_artifacts: false,
        };
        let err = build_parser(g.clone(), options()).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<GLRError>(),
            Some(GLRError::ComplexSymbolsNotNormalized { .. })
        ));
        g.try_normalize().unwrap();
        assert_eq!(g.rules[&owner][0].rhs, [Symbol::Terminal(token)]);
        build_parser(g, options()).unwrap();

        let (oversized, owner, token) = nested(DEPTH, repeat);
        assert!(matches!(
            FirstFollowSets::compute(&oversized),
            Err(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
        ));
        unchanged(&oversized, owner, token, DEPTH, true);
        oversized.drop_iterative();
    });
}

#[test]
fn late_alias_error_discards_deep_helpers_and_restores_the_original_rule() {
    use adze_ir::{AliasSequence, FieldId};
    test_stack(|| {
        let (mut g, owner, token) = nested(32_768, sequence);
        let rule = &mut g.rules.get_mut(&owner).unwrap()[0];
        let deep = rule.rhs.pop().unwrap();
        let pair = Symbol::Sequence(vec![Symbol::Terminal(token), Symbol::Terminal(token)]);
        rule.rhs = vec![
            pair,
            Symbol::Optional(Box::new(deep.clone())),
            Symbol::Repeat(Box::new(deep.clone())),
            deep,
        ];
        let id = rule.production_id;
        rule.fields.push((FieldId(1), 2));
        g.fields.insert(FieldId(1), "items".into());
        g.alias_sequences.insert(
            id,
            AliasSequence {
                aliases: vec![Some("ambiguous".into()), None, None, None],
            },
        );
        assert!(matches!(g.try_normalize(),
            Err(GrammarError::AliasOnExpandedSequence { lhs, production_id }) if lhs == owner && production_id == id));
        assert_eq!(g.all_rules().count(), 1);
        assert_eq!(g.rules[&owner][0].fields, [(FieldId(1), 2)]);
        assert_eq!(
            g.alias_sequences[&id].aliases[0].as_deref(),
            Some("ambiguous")
        );
        assert!(g.optional_origins.is_empty());
        assert!(g.repeat_field_origins.is_empty());
        g.drop_iterative();
    });
}

fn normalized_origin(depth: usize, wrap: fn(Box<Symbol>) -> Symbol, scanner: bool) -> Grammar {
    use adze_ir::{ExternalToken, FieldId};
    let (mut g, owner, _) = nested(depth, sequence);
    let rule = &mut g.rules.get_mut(&owner).unwrap()[0];
    let child = rule.rhs.pop().unwrap();
    rule.rhs.push(wrap(Box::new(child)));
    rule.fields.push((FieldId(1), 0));
    g.fields.insert(FieldId(1), "part".into());
    if scanner {
        g.externals.push(ExternalToken {
            name: "external".into(),
            symbol_id: SymbolId(9),
        });
    }
    g.try_normalize().unwrap();
    g
}

#[test]
fn duplicate_and_unused_composites_are_refused_before_ordering_kernel_keys() {
    use adze_glr_core::{build_lr1_automaton, lib_v2::build_lr1_automaton_v2};
    test_stack(|| {
        for duplicate in [true, false] {
            let (mut g, owner, token) = nested(32_768, sequence);
            let mut second = g.rules[&owner][0].clone();
            second.production_id = adze_ir::ProductionId(1);
            if !duplicate {
                second.lhs = SymbolId(19);
                let item = &mut g.rules.get_mut(&owner).unwrap()[0].rhs[0];
                // Move the second deep tree into the unused bucket too.
                let deep = std::mem::replace(item, Symbol::Terminal(token));
                second.rhs.push(deep);
            }
            g.add_rule(second);
            g.refresh_production_ids().unwrap();
            let ff = FirstFollowSets::compute(&g).unwrap();
            for build in [build_lr1_automaton, build_lr1_automaton_v2] {
                assert!(matches!(
                    build(&g, &ff),
                    Err(GLRError::ComplexSymbolsNotNormalized { .. })
                ));
            }
            g.drop_iterative();
        }
    });
}

#[test]
fn optional_validation_borrows_the_present_branch_at_every_depth() {
    use adze_ir::field_origin::{self, OptionalOriginError};
    test_stack(|| {
        let directory = tempfile::tempdir().unwrap();
        for depth in [1, 32_768] {
            let mut g = normalized_origin(depth, Symbol::Optional, false);
            let (&helper, origin) = g.optional_origins.iter().next().unwrap();
            for compress_tables in [false, true] {
                let error = build_parser(
                    g.clone(),
                    BuildOptions {
                        out_dir: directory.path().display().to_string(),
                        emit_artifacts: false,
                        compress_tables,
                    },
                )
                .unwrap_err();
                assert_eq!(
                    error.downcast_ref::<OptionalOriginError>(),
                    Some(&OptionalOriginError { helper })
                );
            }
            // A hand-built raw helper can itself contain the retained tree.
            g.rules.get_mut(&helper).unwrap()[origin.present_alternative].rhs =
                vec![origin.present.clone()];
            field_origin::validate(&g).unwrap();
            g.drop_iterative();
        }
    });
}

#[test]
fn repeated_items_preserve_shallow_generation_with_and_without_a_scanner() {
    test_stack(|| {
        let directory = tempfile::tempdir().unwrap();
        for wrap in [Symbol::Repeat, Symbol::RepeatOne] {
            for scanner in [false, true] {
                for compress_tables in [false, true] {
                    let generate = |depth| {
                        let g = normalized_origin(depth, wrap, scanner);
                        assert_eq!(g.repeat_field_origins.len(), 1);
                        build_parser(
                            g,
                            BuildOptions {
                                out_dir: directory.path().display().to_string(),
                                emit_artifacts: false,
                                compress_tables,
                            },
                        )
                        .unwrap()
                    };
                    let shallow = generate(1);
                    let deep = generate(32_768);
                    assert_eq!(deep.node_types_json, shallow.node_types_json);
                    assert_eq!(deep.parser_code, shallow.parser_code);
                }
            }
        }
    });
}

#[test]
fn debug_ir_checks_the_json_reader_limit_before_writing_artifacts() {
    test_stack(|| {
        let directory = tempfile::tempdir().unwrap();
        let generate = |depth| {
            build_parser(
                normalized_origin(depth, Symbol::RepeatOne, false),
                BuildOptions {
                    out_dir: directory.path().display().to_string(),
                    emit_artifacts: true,
                    compress_tables: true,
                },
            )
        };
        // Grammar, origin list and record, two containers per Sequence
        // plus one terminal object. 61 levels take 126, 62 take 128.
        let result = generate(61).unwrap();
        let parser = std::path::PathBuf::from(&result.parser_path);
        let dir = parser.parent().unwrap();
        let ir = dir.join("grammar.ir.json");
        let nodes = dir.join("NODE_TYPES.json");
        let saved = std::fs::read(&ir).unwrap();
        let source = std::fs::read(&parser).unwrap();
        let types = std::fs::read(&nodes).unwrap();
        let decoded: Grammar = serde_json::from_slice(&saved).unwrap();
        assert_eq!(decoded.repeat_field_origins.len(), 1);
        let rejected = normalized_origin(62, Symbol::RepeatOne, false);
        let json = serde_json::to_vec(&rejected).unwrap();
        let error = serde_json::from_slice::<Grammar>(&json).unwrap_err();
        assert!(error.to_string().contains("recursion limit"), "{error}");
        for depth in [62, 32_768] {
            let error = generate(depth).unwrap_err();
            assert!(matches!(error.downcast_ref::<adze_tool::ToolError>(),
                Some(adze_tool::ToolError::Other(msg)) if msg.contains("grammar.ir.json") && msg.contains("emit_artifacts")));
            assert_eq!(std::fs::read(&ir).unwrap(), saved);
            assert_eq!(std::fs::read(&parser).unwrap(), source);
            assert_eq!(std::fs::read(&nodes).unwrap(), types);
        }
    });
}

#[test]
fn owned_scanner_and_v2_refusal_release_the_table_copy() {
    use adze_glr_core::{build_lr1_automaton, lib_v2::build_lr1_automaton_v2};
    use adze_tablegen::external_scanner_v2::ExternalScannerGenerator;
    test_stack(|| {
        let mut g = normalized_origin(32_768, Symbol::Repeat, true);
        let token = g.tokens.values().next().unwrap().clone();
        g.tokens.insert(
            SymbolId(0),
            adze_ir::Token {
                name: "public_zero".into(),
                ..token
            },
        );
        let ff = FirstFollowSets::compute(&g).unwrap();
        assert!(matches!(build_lr1_automaton_v2(&g, &ff),
            Err(GLRError::StateMachine(msg)) if msg.contains("symbol 0")));
        let table = build_lr1_automaton(&g, &ff).unwrap();
        let generator = ExternalScannerGenerator::new(g, table);
        assert_eq!(generator.generate_symbol_map().len(), 1);
        assert!(!generator.compute_state_validity().is_empty());
    });
}
