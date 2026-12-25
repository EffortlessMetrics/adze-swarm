// Comprehensive validation tests for table compression algorithms
use adze_glr_core::{Action, FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
use adze_tablegen::compression::{
    BitPackedActionTable, compress_action_table, compress_goto_table, decompress_action,
    decompress_goto,
};
use std::collections::HashMap;

#[test]
fn test_action_table_compression_round_trip() {
    // Create a grammar with various action types
    let mut grammar = Grammar::new("test_compression".to_string());

    // Terminals
    let a_id = SymbolId(1);
    grammar.tokens.insert(
        a_id,
        Token {
            name: "a".to_string(),
            pattern: TokenPattern::String("a".to_string()),
            fragile: false,
        },
    );

    let b_id = SymbolId(2);
    grammar.tokens.insert(
        b_id,
        Token {
            name: "b".to_string(),
            pattern: TokenPattern::String("b".to_string()),
            fragile: false,
        },
    );

    let c_id = SymbolId(3);
    grammar.tokens.insert(
        c_id,
        Token {
            name: "c".to_string(),
            pattern: TokenPattern::String("c".to_string()),
            fragile: false,
        },
    );

    // Nonterminals
    let s_id = SymbolId(4);
    grammar.rule_names.insert(s_id, "S".to_string());

    let a_nt_id = SymbolId(5);
    grammar.rule_names.insert(a_nt_id, "A".to_string());

    // Rules to create diverse actions
    // S → A c
    grammar.add_rule(Rule {
        production_id: ProductionId(0),
        lhs: s_id,
        rhs: vec![Symbol::NonTerminal(a_nt_id), Symbol::Terminal(c_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // A → a b
    grammar.add_rule(Rule {
        production_id: ProductionId(1),
        lhs: a_nt_id,
        rhs: vec![Symbol::Terminal(a_id), Symbol::Terminal(b_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // A → a (creates shift-reduce conflict)
    grammar.add_rule(Rule {
        production_id: ProductionId(2),
        lhs: a_nt_id,
        rhs: vec![Symbol::Terminal(a_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // Build parse table
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();

    // Compress the action table
    let compressed = compress_action_table(&parse_table.action_table);

    // Decompress and verify each action matches
    for state in 0..parse_table.state_count {
        for symbol in 0..parse_table.symbol_count {
            let original_actions = &parse_table.action_table[state][symbol];
            let decompressed = decompress_action(&compressed, state, symbol);

            // For GLR, we need to handle ActionCell (Vec<Action>)
            // For single actions, take the first one; for multiple actions, compare all
            let expected_action = if original_actions.len() == 1 {
                &original_actions[0]
            } else if original_actions.is_empty() {
                &Action::Error // Empty cell defaults to Error
            } else {
                // For multiple actions, we expect the decompressed to be a Fork
                // containing all the actions. This test assumes single actions for now.
                &original_actions[0] // Take first for compatibility
            };

            assert_eq!(
                expected_action, &decompressed,
                "Action mismatch at state {}, symbol {}: {:?} != {:?}",
                state, symbol, expected_action, decompressed
            );
        }
    }
}

#[test]
fn test_goto_table_compression_round_trip() {
    // Create a grammar with nonterminals for goto table
    let mut grammar = Grammar::new("test_goto".to_string());

    // Terminals
    let a_id = SymbolId(1);
    grammar.tokens.insert(
        a_id,
        Token {
            name: "a".to_string(),
            pattern: TokenPattern::String("a".to_string()),
            fragile: false,
        },
    );

    // Multiple nonterminals for goto transitions
    let s_id = SymbolId(2);
    grammar.rule_names.insert(s_id, "S".to_string());

    let a_nt_id = SymbolId(3);
    grammar.rule_names.insert(a_nt_id, "A".to_string());

    let b_nt_id = SymbolId(4);
    grammar.rule_names.insert(b_nt_id, "B".to_string());

    // S → A B
    grammar.add_rule(Rule {
        production_id: ProductionId(0),
        lhs: s_id,
        rhs: vec![Symbol::NonTerminal(a_nt_id), Symbol::NonTerminal(b_nt_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // A → a
    grammar.add_rule(Rule {
        production_id: ProductionId(1),
        lhs: a_nt_id,
        rhs: vec![Symbol::Terminal(a_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // B → a
    grammar.add_rule(Rule {
        production_id: ProductionId(2),
        lhs: b_nt_id,
        rhs: vec![Symbol::Terminal(a_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // Build parse table
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();

    // Extract goto table (transitions on nonterminals)
    let mut goto_table = vec![vec![None; parse_table.symbol_count]; parse_table.state_count];
    #[expect(
        clippy::needless_range_loop,
        reason = "state index used in multi-level access into action_table and goto_table; enumerate requires destructuring both"
    )]
    for state in 0..parse_table.state_count {
        for (symbol_id, &index) in &parse_table.symbol_to_index {
            // Check if this symbol is a nonterminal
            if grammar.rule_names.contains_key(symbol_id) {
                // Check if there's a shift action for this nonterminal in the action cell
                let actions = &parse_table.action_table[state][index];
                for action in actions {
                    if let Action::Shift(target) = action {
                        goto_table[state][index] = Some(*target);
                        break; // Take the first shift action
                    }
                }
            }
        }
    }

    // Compress the goto table
    let compressed = compress_goto_table(&goto_table);

    // Decompress and verify each goto matches
    #[expect(
        clippy::needless_range_loop,
        reason = "state and symbol indices passed directly to decompress_goto; enumerate would require tuple destructuring"
    )]
    for state in 0..parse_table.state_count {
        #[expect(
            clippy::needless_range_loop,
            reason = "symbol index used to access goto_table and passed to decompress_goto"
        )]
        for symbol in 0..parse_table.symbol_count {
            let original = goto_table[state][symbol];
            let decompressed = decompress_goto(&compressed, state, symbol);

            assert_eq!(
                original, decompressed,
                "Goto mismatch at state {}, symbol {}: {:?} != {:?}",
                state, symbol, original, decompressed
            );
        }
    }
}

#[test]
fn test_compression_with_fork_actions() {
    // Create a grammar with conflicts that generate Fork actions
    let mut grammar = Grammar::new("ambiguous".to_string());

    // Classic dangling else
    let if_id = SymbolId(1);
    grammar.tokens.insert(
        if_id,
        Token {
            name: "if".to_string(),
            pattern: TokenPattern::String("if".to_string()),
            fragile: false,
        },
    );

    let then_id = SymbolId(2);
    grammar.tokens.insert(
        then_id,
        Token {
            name: "then".to_string(),
            pattern: TokenPattern::String("then".to_string()),
            fragile: false,
        },
    );

    let else_id = SymbolId(3);
    grammar.tokens.insert(
        else_id,
        Token {
            name: "else".to_string(),
            pattern: TokenPattern::String("else".to_string()),
            fragile: false,
        },
    );

    let stmt_id = SymbolId(4);
    grammar.rule_names.insert(stmt_id, "stmt".to_string());

    let expr_id = SymbolId(5);
    grammar.rule_names.insert(expr_id, "expr".to_string());

    // stmt → if expr then stmt
    grammar.add_rule(Rule {
        production_id: ProductionId(0),
        lhs: stmt_id,
        rhs: vec![
            Symbol::Terminal(if_id),
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(then_id),
            Symbol::NonTerminal(stmt_id),
        ],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // stmt → if expr then stmt else stmt (dangling else conflict)
    grammar.add_rule(Rule {
        production_id: ProductionId(1),
        lhs: stmt_id,
        rhs: vec![
            Symbol::Terminal(if_id),
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(then_id),
            Symbol::NonTerminal(stmt_id),
            Symbol::Terminal(else_id),
            Symbol::NonTerminal(stmt_id),
        ],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // stmt → expr
    grammar.add_rule(Rule {
        production_id: ProductionId(2),
        lhs: stmt_id,
        rhs: vec![Symbol::NonTerminal(expr_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // expr → if (simple expression)
    grammar.add_rule(Rule {
        production_id: ProductionId(3),
        lhs: expr_id,
        rhs: vec![Symbol::Terminal(if_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // Build parse table with conflicts
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();

    // Debug output: Print table structure
    println!("\n=== Parse Table Debug Info ===");
    println!("Number of states: {}", parse_table.state_count);
    println!("Number of symbols: {}", parse_table.symbol_count);
    println!("Symbol to index mapping: {:?}", parse_table.symbol_to_index);

    // Debug output: Print all actions to see what was generated
    println!("\n=== All Actions in Parse Table ===");
    let mut action_counts = HashMap::new();
    for state in 0..parse_table.state_count {
        println!("\nState {}:", state);
        for symbol in 0..parse_table.symbol_count {
            let actions = &parse_table.action_table[state][symbol];
            if !actions.is_empty() {
                // Find which symbol this index corresponds to
                let symbol_id = parse_table
                    .symbol_to_index
                    .iter()
                    .find(|&(_, &idx)| idx == symbol)
                    .map(|(id, _)| id);

                let symbol_name = if let Some(id) = symbol_id {
                    if let Some(token) = grammar.tokens.get(id) {
                        token.name.clone()
                    } else if let Some(rule_name) = grammar.rule_names.get(id) {
                        rule_name.clone()
                    } else {
                        format!("Unknown({})", id.0)
                    }
                } else {
                    format!("Index{}", symbol)
                };

                if actions.len() == 1 {
                    println!("  Symbol {} ({}): {:?}", symbol, symbol_name, &actions[0]);
                } else {
                    println!(
                        "  Symbol {} ({}): {} actions: {:?}",
                        symbol,
                        symbol_name,
                        actions.len(),
                        actions
                    );
                }

                // Count action types for each action in the cell
                for action in actions {
                    let action_type = match action {
                        Action::Error => "Error",
                        Action::Shift(_) => "Shift",
                        Action::Reduce(_) => "Reduce",
                        Action::Accept => "Accept",
                        Action::Fork(_) => "Fork",
                        _ => "Unknown",
                    };
                    *action_counts.entry(action_type).or_insert(0) += 1;
                }
            }
        }
    }

    println!("\n=== Action Type Summary ===");
    for (action_type, count) in &action_counts {
        println!("{}: {}", action_type, count);
    }

    // Debug output: Check for conflicts during construction
    println!("\n=== Checking for Shift-Reduce Conflicts ===");
    // Look for states where we have both shift and reduce actions on the same symbol
    let _conflict_count = 0;
    for state in 0..parse_table.state_count {
        for symbol in 0..parse_table.symbol_count {
            let actions = &parse_table.action_table[state][symbol];

            // Skip if no actions (equivalent to Error)
            if actions.is_empty() {
                continue;
            }

            // For debugging shift-reduce conflicts, we'd need to look at the construction phase
            // Let's at least see what actions we have
            for action in actions {
                if matches!(action, Action::Shift(_)) {
                    // Check if there's a potential reduce on the same lookahead
                    // This is a simplified check - real conflict detection happens during construction
                    println!("State {} has Shift action on symbol {}", state, symbol);
                } else if matches!(action, Action::Reduce(_)) {
                    println!("State {} has Reduce action on symbol {}", state, symbol);
                }
            }
        }
    }

    // Count Fork actions and multi-action cells
    let mut fork_count = 0;
    let mut multi_action_count = 0;
    for state in 0..parse_table.state_count {
        for symbol in 0..parse_table.symbol_count {
            let actions = &parse_table.action_table[state][symbol];

            // Check for Fork actions within the cell
            for action in actions {
                if matches!(action, Action::Fork(_)) {
                    fork_count += 1;
                    if let Action::Fork(fork_actions) = action {
                        println!("\nFound Fork action at state {}, symbol {}:", state, symbol);
                        for (i, sub_action) in fork_actions.iter().enumerate() {
                            println!("  Fork option {}: {:?}", i, sub_action);
                        }
                    }
                }
            }

            // Count cells with multiple actions (GLR conflicts)
            if actions.len() > 1 {
                multi_action_count += 1;
                println!(
                    "\nMulti-action cell at state {}, symbol {}: {} actions",
                    state,
                    symbol,
                    actions.len()
                );
                for (i, action) in actions.iter().enumerate() {
                    println!("  Action {}: {:?}", i, action);
                }
            }
        }
    }

    // Print grammar rules for reference
    println!("\n=== Grammar Rules ===");
    for (symbol_id, rules) in &grammar.rules {
        println!(
            "Rules for {} (SymbolId {}):",
            grammar
                .rule_names
                .get(symbol_id)
                .unwrap_or(&"Unknown".to_string()),
            symbol_id.0
        );
        for rule in rules {
            println!("  Production {}: {} ->", rule.production_id.0, rule.lhs.0);
            for symbol in &rule.rhs {
                match symbol {
                    Symbol::Terminal(id) => {
                        if let Some(token) = grammar.tokens.get(id) {
                            print!(" {}", token.name);
                        } else {
                            print!(" T{}", id.0);
                        }
                    }
                    Symbol::NonTerminal(id) => {
                        if let Some(name) = grammar.rule_names.get(id) {
                            print!(" {}", name);
                        } else {
                            print!(" NT{}", id.0);
                        }
                    }
                    Symbol::External(id) => {
                        print!(" EXT{}", id.0);
                    }
                    Symbol::Optional(_s) => {
                        print!(" (");
                        // Recursively print the optional symbol
                        print!("optional");
                        print!(")");
                    }
                    Symbol::Repeat(_s) => {
                        print!(" (");
                        print!("repeat");
                        print!(")");
                    }
                    Symbol::RepeatOne(_s) => {
                        print!(" (");
                        print!("repeat1");
                        print!(")");
                    }
                    Symbol::Choice(choices) => {
                        print!(" (choice");
                        for _ in choices {
                            print!(" ...)");
                        }
                        print!(")");
                    }
                    Symbol::Sequence(seq) => {
                        print!(" (seq");
                        for _ in seq {
                            print!(" ...)");
                        }
                        print!(")");
                    }
                    Symbol::Epsilon => {
                        print!(" ε");
                    }
                }
            }
            println!();
        }
    }

    println!("\n=== Fork Action Count: {} ===", fork_count);
    println!("=== Multi-Action Cell Count: {} ===", multi_action_count);

    // In GLR, we expect either Fork actions OR multi-action cells (conflicts)
    assert!(
        fork_count > 0 || multi_action_count > 0,
        "Expected Fork actions or multi-action cells in ambiguous grammar"
    );

    // Compress and decompress
    let compressed = compress_action_table(&parse_table.action_table);

    // Verify Fork actions and multi-action cells are preserved
    for state in 0..parse_table.state_count {
        for symbol in 0..parse_table.symbol_count {
            let original_actions = &parse_table.action_table[state][symbol];
            let decompressed = decompress_action(&compressed, state, symbol);

            // Handle different cases based on the original action cell content
            if original_actions.is_empty() {
                // Empty cell should decompress to Error
                assert_eq!(
                    decompressed,
                    Action::Error,
                    "Empty cell should decompress to Error at state {}, symbol {}",
                    state,
                    symbol
                );
            } else if original_actions.len() == 1 {
                // Single action cell
                let original = &original_actions[0];

                // Special check for Fork actions
                if let Action::Fork(original_fork_actions) = original {
                    if let Action::Fork(decompressed_fork_actions) = &decompressed {
                        assert_eq!(
                            original_fork_actions.len(),
                            decompressed_fork_actions.len(),
                            "Fork action count mismatch at state {}, symbol {}",
                            state,
                            symbol
                        );

                        for (i, (orig, decomp)) in original_fork_actions
                            .iter()
                            .zip(decompressed_fork_actions.iter())
                            .enumerate()
                        {
                            assert_eq!(
                                orig, decomp,
                                "Fork action {} mismatch at state {}, symbol {}",
                                i, state, symbol
                            );
                        }
                    } else {
                        panic!(
                            "Fork action not preserved at state {}, symbol {}: {:?} != {:?}",
                            state, symbol, original, decompressed
                        );
                    }
                } else {
                    assert_eq!(
                        original, &decompressed,
                        "Single action mismatch at state {}, symbol {}",
                        state, symbol
                    );
                }
            } else {
                // Multi-action cell - the compression should represent this as a Fork
                // or handle it appropriately. For now, we'll check if it creates a Fork.
                if let Action::Fork(decompressed_fork_actions) = &decompressed {
                    assert_eq!(
                        original_actions.len(),
                        decompressed_fork_actions.len(),
                        "Multi-action cell count mismatch at state {}, symbol {}",
                        state,
                        symbol
                    );

                    // Verify each action is preserved
                    for (orig, decomp) in original_actions
                        .iter()
                        .zip(decompressed_fork_actions.iter())
                    {
                        assert_eq!(
                            orig, decomp,
                            "Multi-action mismatch at state {}, symbol {}",
                            state, symbol
                        );
                    }
                } else {
                    // If not a Fork, it should be the first action for backward compatibility
                    assert_eq!(
                        &original_actions[0], &decompressed,
                        "Multi-action cell fallback mismatch at state {}, symbol {}",
                        state, symbol
                    );
                }
            }
        }
    }
}

fn packing_input(table: &adze_glr_core::ParseTable) -> Vec<Vec<Action>> {
    table
        .action_table
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| match cell.as_slice() {
                    [] => Action::Error,
                    [action] => action.clone(),
                    _ => Action::Fork(cell.clone()),
                })
                .collect()
        })
        .collect()
}

#[test]
fn bit_packed_keeps_tied_syntax_rules_sharing_sparse_metadata() {
    use Symbol::{NonTerminal as Nt, Terminal as T};
    use adze_ir::{Associativity, PrecedenceKind, RuleId};

    let [minus, n, x, y, s, e, b, c] = [1, 2, 3, 4, 5, 6, 7, 8].map(SymbolId);
    let mut grammar = Grammar::new("packed_tie".into());
    for (id, text) in [(minus, "-"), (n, "n"), (x, "x"), (y, "y")] {
        grammar.tokens.insert(
            id,
            Token {
                name: text.into(),
                pattern: TokenPattern::String(text.into()),
                fragile: false,
            },
        );
    }
    // B and C outrank subtraction, but only a later token distinguishes
    // them. Their empty production metadata also fits the prefix rule,
    // which consumes two symbols instead of one.
    for (lhs, rhs, level, pid) in [
        (s, vec![Nt(e)], None, 0),
        (s, vec![Nt(b), T(minus), T(x)], None, 1),
        (s, vec![Nt(c), T(minus), T(y)], None, 2),
        (e, vec![Nt(e), T(minus), Nt(e)], Some(1), 3),
        (e, vec![T(minus), Nt(e)], Some(3), 37),
        (e, vec![T(n)], None, 5),
        (b, vec![Nt(e)], Some(2), 37),
        (c, vec![Nt(e)], Some(2), 37),
    ] {
        grammar.add_rule(Rule {
            lhs,
            rhs,
            precedence: level.map(PrecedenceKind::Static),
            associativity: level.map(|_| Associativity::Left),
            fields: vec![],
            production_id: ProductionId(pid),
        });
    }
    grammar.refresh_production_ids().unwrap();
    let table =
        build_lr1_automaton(&grammar, &FirstFollowSets::compute(&grammar).unwrap()).unwrap();
    assert_eq!(
        table
            .grammar
            .rule_ids_for_production(ProductionId(37))
            .collect::<Vec<_>>(),
        [RuleId(4), RuleId(6), RuleId(7)]
    );
    assert_eq!(table.rules[4].rhs_len, 2);
    assert_eq!((table.rules[6].lhs, table.rules[7].lhs), (b, c));
    let state = table.goto(table.initial_state, e).unwrap();
    let reductions = table.actions(state, minus);
    assert_eq!(reductions.len(), 2);
    for id in [6, 7] {
        assert!(reductions.contains(&Action::Reduce(RuleId(id))));
    }
    let rows = packing_input(&table);
    let packed = BitPackedActionTable::from_table(&rows);
    assert_eq!(
        packed.decompress(usize::from(state.0), table.symbol_to_index[&minus]),
        Action::Fork(reductions.to_vec())
    );
    let mut prefix = false;
    for (state, row) in rows.iter().enumerate() {
        for (column, action) in row.iter().enumerate() {
            let actual = packed.decompress(state, column);
            assert_eq!(&actual, action, "state {state}, column {column}");
            prefix |= actual == Action::Reduce(RuleId(4));
        }
    }
    assert!(prefix, "expected a separate two-symbol reduction");
}

/// Test bit-packed compression with all action types
#[test]
fn test_bit_packed_round_trip() {
    let grammar = create_conflict_grammar(); // Grammar with Fork actions
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();

    // Convert GLR action table to legacy format for BitPackedActionTable
    let legacy_action_table = packing_input(&parse_table);

    // Create bit-packed representation
    let bit_packed = BitPackedActionTable::from_table(&legacy_action_table);

    // Track action type counts for validation
    let mut error_count = 0;
    let mut shift_count = 0;
    let mut reduce_count = 0;
    let mut accept_count = 0;
    let mut fork_count = 0;

    // Verify every cell matches after decompression
    #[expect(
        clippy::needless_range_loop,
        reason = "state and symbol indices used to access both legacy_action_table and bit_packed.decompress; enumerate would require tuple destructuring"
    )]
    for state in 0..parse_table.state_count {
        #[expect(
            clippy::needless_range_loop,
            reason = "symbol index used to access legacy_action_table and passed to bit_packed.decompress"
        )]
        for symbol in 0..parse_table.symbol_count {
            let original_legacy = &legacy_action_table[state][symbol];
            let decompressed = bit_packed.decompress(state, symbol);

            // Count action types using the legacy representation
            match original_legacy {
                Action::Error => error_count += 1,
                Action::Shift(_) => shift_count += 1,
                Action::Reduce(_) => reduce_count += 1,
                Action::Accept => accept_count += 1,
                Action::Fork(_) => fork_count += 1,
                _ => {}
            }

            assert_eq!(
                *original_legacy, decompressed,
                "Bit-packed mismatch at state {} symbol {}: {:?} vs {:?}",
                state, symbol, original_legacy, decompressed
            );
        }
    }

    // Ensure we tested various action types
    println!(
        "Action counts - Error: {}, Shift: {}, Reduce: {}, Accept: {}, Fork: {}",
        error_count, shift_count, reduce_count, accept_count, fork_count
    );
    assert!(error_count > 0, "No Error actions found");
    assert!(shift_count > 0, "No Shift actions found");
    assert!(reduce_count > 0, "No Reduce actions found");
    assert!(accept_count > 0, "No Accept actions found");
    assert!(fork_count > 0, "Expected the dangling-else conflict");
}

/// Test compression with large grammar
#[test]
fn test_large_grammar_compression() {
    let grammar = create_large_grammar(50); // 50 rules
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();

    let original_size = parse_table.state_count * parse_table.symbol_count;

    // Test row deduplication compression
    let compressed = compress_action_table(&parse_table.action_table);
    // Cannot access private field unique_rows
    // let compression_ratio = compressed.unique_rows.len() as f64 / parse_table.state_count as f64;

    println!("Large grammar compression:");
    println!("  States: {}", parse_table.state_count);
    println!("  Symbols: {}", parse_table.symbol_count);
    println!("  Original cells: {}", original_size);
    // println!("  Unique rows: {}", compressed.unique_rows.len());
    // println!("  Compression ratio: {:.2}%", compression_ratio * 100.0);

    // Verify compression maintains correctness
    for state in 0..parse_table.state_count {
        for symbol in 0..parse_table.symbol_count {
            let original_actions = &parse_table.action_table[state][symbol];
            let decompressed = decompress_action(&compressed, state, symbol);

            // Handle GLR action cells
            let expected = if original_actions.is_empty() {
                Action::Error
            } else if original_actions.len() == 1 {
                original_actions[0].clone()
            } else {
                // Multi-action cells should ideally be Fork actions
                // For now, just take the first action for compatibility
                original_actions[0].clone()
            };

            assert_eq!(
                expected, decompressed,
                "Large grammar compression mismatch at state {}, symbol {}",
                state, symbol
            );
        }
    }
}

/// Test edge cases
#[test]
fn test_compression_edge_cases() {
    // Empty table
    let empty_table: Vec<Vec<Vec<Action>>> = vec![];
    let _compressed = compress_action_table(&empty_table);
    // Cannot access private field unique_rows
    // assert_eq!(compressed.unique_rows.len(), 0);

    // Single cell table with empty action cell (equivalent to Error)
    let single_cell = vec![vec![vec![]]];
    let compressed = compress_action_table(&single_cell);
    // Cannot access private field unique_rows
    // assert_eq!(compressed.unique_rows.len(), 1);
    assert_eq!(decompress_action(&compressed, 0, 0), Action::Error);

    // Single cell table with Error action
    let single_error_cell = vec![vec![vec![Action::Error]]];
    let compressed = compress_action_table(&single_error_cell);
    assert_eq!(decompress_action(&compressed, 0, 0), Action::Error);

    // All identical rows with empty cells
    let identical_rows = vec![
        vec![vec![], vec![], vec![]], // Empty action cells
        vec![vec![], vec![], vec![]],
        vec![vec![], vec![], vec![]],
    ];
    let _compressed = compress_action_table(&identical_rows);
    // Cannot access private field unique_rows
    // assert_eq!(compressed.unique_rows.len(), 1);
}

/// Compression performance test
#[test]
fn test_compression_performance() {
    use std::time::Instant;

    let sizes = vec![10, 50, 100];

    for size in sizes {
        let grammar = create_large_grammar(size);
        let first_follow = FirstFollowSets::compute(&grammar).unwrap();
        let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();

        // Time compression
        let start = Instant::now();
        let compressed = compress_action_table(&parse_table.action_table);
        let compress_time = start.elapsed();

        // Time decompression of all cells
        let start = Instant::now();
        for state in 0..parse_table.state_count {
            for symbol in 0..parse_table.symbol_count {
                let _ = decompress_action(&compressed, state, symbol);
            }
        }
        let decompress_time = start.elapsed();

        println!("Grammar size {} rules:", size);
        println!("  Compression time: {:?}", compress_time);
        println!("  Full decompression time: {:?}", decompress_time);
        println!("  Compression ratio: {:.2}%", 100.0); // Cannot access private field unique_rows
    }
}

// Helper function to create conflict grammar with dangling else
fn create_conflict_grammar() -> Grammar {
    // Dangling else grammar
    let mut grammar = Grammar::new("if_then_else".to_string());

    let stmt_id = SymbolId(0);
    let if_id = SymbolId(1);
    let then_id = SymbolId(2);
    let else_id = SymbolId(3);
    let expr_id = SymbolId(4);
    let other_id = SymbolId(5);

    // Terminals
    grammar.tokens.insert(
        if_id,
        Token {
            name: "if".to_string(),
            pattern: TokenPattern::String("if".to_string()),
            fragile: false,
        },
    );
    grammar.tokens.insert(
        then_id,
        Token {
            name: "then".to_string(),
            pattern: TokenPattern::String("then".to_string()),
            fragile: false,
        },
    );
    grammar.tokens.insert(
        else_id,
        Token {
            name: "else".to_string(),
            pattern: TokenPattern::String("else".to_string()),
            fragile: false,
        },
    );
    grammar.tokens.insert(
        expr_id,
        Token {
            name: "expr".to_string(),
            pattern: TokenPattern::String("expr".to_string()),
            fragile: false,
        },
    );
    grammar.tokens.insert(
        other_id,
        Token {
            name: "other".to_string(),
            pattern: TokenPattern::String("other".to_string()),
            fragile: false,
        },
    );

    // Non-terminal
    grammar.rule_names.insert(stmt_id, "stmt".to_string());

    // Rules creating shift-reduce conflict
    // stmt -> if expr then stmt
    grammar.add_rule(Rule {
        production_id: ProductionId(0),
        lhs: stmt_id,
        rhs: vec![
            Symbol::Terminal(if_id),
            Symbol::Terminal(expr_id),
            Symbol::Terminal(then_id),
            Symbol::NonTerminal(stmt_id),
        ],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // stmt -> if expr then stmt else stmt
    grammar.add_rule(Rule {
        production_id: ProductionId(1),
        lhs: stmt_id,
        rhs: vec![
            Symbol::Terminal(if_id),
            Symbol::Terminal(expr_id),
            Symbol::Terminal(then_id),
            Symbol::NonTerminal(stmt_id),
            Symbol::Terminal(else_id),
            Symbol::NonTerminal(stmt_id),
        ],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // stmt -> other
    grammar.add_rule(Rule {
        production_id: ProductionId(2),
        lhs: stmt_id,
        rhs: vec![Symbol::Terminal(other_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
    });

    // The start symbol is determined by the first rule in the grammar
    grammar
}

fn create_large_grammar(num_rules: usize) -> Grammar {
    let mut grammar = Grammar::new("large".to_string());

    // Create symbols
    let start_id = SymbolId(0);
    grammar.rule_names.insert(start_id, "start".to_string());

    // Create terminals
    for i in 0..10 {
        let id = SymbolId(i + 1);
        grammar.tokens.insert(
            id,
            Token {
                name: format!("t{}", i),
                pattern: TokenPattern::String(format!("t{}", i)),
                fragile: false,
            },
        );
    }

    // Create non-terminals and rules
    // Keep the generated non-terminal space bounded to the same band used on LHS.
    // This avoids introducing named symbols that never participate as non-terminals
    // in the grammar, which violates automaton partition invariants.
    for i in 0..num_rules {
        let nt_index = i % 5;
        let nt_id = SymbolId((nt_index + 11) as u16);
        grammar
            .rule_names
            .entry(nt_id)
            .or_insert_with(|| format!("nt{}", nt_index));

        // Create rules with varying patterns
        let rule_id = ProductionId(i as u16);
        let rhs = match i % 5 {
            0 => vec![Symbol::Terminal(SymbolId(1))],
            1 => vec![Symbol::Terminal(SymbolId(2)), Symbol::Terminal(SymbolId(3))],
            2 => vec![Symbol::NonTerminal(start_id), Symbol::Terminal(SymbolId(4))],
            3 => vec![
                Symbol::Terminal(SymbolId(5)),
                Symbol::NonTerminal(nt_id),
                Symbol::Terminal(SymbolId(6)),
            ],
            _ => vec![Symbol::NonTerminal(nt_id)],
        };

        let lhs = if i == 0 {
            start_id
        } else {
            SymbolId((i % 5 + 11) as u16)
        };
        grammar.add_rule(Rule {
            production_id: rule_id,
            lhs,
            rhs,
            precedence: None,
            associativity: None,
            fields: vec![],
        });
    }

    // The start symbol is determined by the first rule in the grammar
    grammar
}
