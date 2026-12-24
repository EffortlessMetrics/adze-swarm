#[path = "fixtures/lex_mode_lookahead/external_grammar.rs"]
mod external_grammar;

use adze_glr_core::{Action, GotoIndexing, LexMode, ParseTable, SymbolMetadata};
use adze_ir::{ExternalToken, Grammar, StateId, SymbolId};
use adze_tablegen::StaticLanguageGenerator;
use adze_tablegen::external_scanner::ExternalScannerGenerator;

#[test]
fn test_language_generation_with_external_scanner() {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_tablegen::AbiLanguageBuilder;
    use adze_tablegen::external_scanner_v2::ExternalScannerGenerator as NativeScanner;

    let grammar = external_grammar::external_grammar();
    let [body, template] = [100, 101].map(SymbolId);
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &sets).unwrap();
    table.validate().unwrap();
    let initial = table.initial_state;
    let [Action::Shift(after_body)] = table.actions(initial, body) else {
        panic!("expected an external body shift")
    };
    let [Action::Shift(after_both)] = table.actions(*after_body, template) else {
        panic!("expected an external template shift")
    };
    let native = NativeScanner::new(grammar.clone(), table.clone());
    let states = native.generate_state_bitmap();
    assert_eq!(states.len(), table.state_count);
    assert_eq!(states[usize::from(initial.0)], [true, false]);
    assert_eq!(states[usize::from(after_body.0)], [false, true]);
    assert_eq!(states[usize::from(after_both.0)], [false, false]);
    let columns = [body, template].map(|id| u16::try_from(table.symbol_to_index[&id]).unwrap());
    assert_ne!(columns, [body.0, template.0]);
    assert_eq!(native.generate_symbol_map(), columns);
    let legacy = ExternalScannerGenerator::new(grammar.clone());
    assert_eq!(legacy.external_token_count(), 2);
    assert!(legacy.has_external_tokens());
    assert_eq!(legacy.generate_symbol_map(), [body.0, template.0]);

    let mut generator = StaticLanguageGenerator::new(grammar, table);
    generator.compress_tables().unwrap();

    // Keep checking the legacy static emitter's count. The downstream
    // pure-Rust build uses AbiLanguageBuilder for the scanner data itself.
    let legacy_module = syn::parse2::<syn::File>(generator.generate_language_code()).unwrap();
    let count = legacy_module.items.iter().find_map(|item| {
        if let syn::Item::Const(item) = item
            && item.ident == "EXTERNAL_TOKEN_COUNT"
            && let syn::Expr::Lit(value) = item.expr.as_ref()
            && let syn::Lit::Int(number) = &value.lit
        {
            return Some(number.base10_parse::<u32>().unwrap());
        }
        None
    });
    assert_eq!(count, Some(2));

    let compressed = generator.compressed_tables.as_ref().unwrap();
    let code = AbiLanguageBuilder::new(&generator.grammar, &generator.parse_table)
        .with_compressed_tables(compressed)
        .try_generate()
        .unwrap();
    let module = syn::parse2::<syn::File>(code).unwrap();
    let mut names = std::collections::BTreeSet::new();
    for item in module.items {
        match item {
            syn::Item::Const(item) => {
                names.insert(item.ident.to_string());
            }
            syn::Item::Static(item) => {
                names.insert(item.ident.to_string());
            }
            _ => {}
        }
    }
    for declaration in [
        "EXTERNAL_TOKEN_COUNT",
        "EXTERNAL_SCANNER_DATA",
        "EXTERNAL_SCANNER_STATES",
        "EXTERNAL_SCANNER_SYMBOL_MAP",
    ] {
        assert!(names.contains(declaration), "missing {declaration}");
    }
}

#[test]
fn test_node_types_include_external_tokens() {
    let mut grammar = Grammar::new("test".to_string());

    // Add external token
    grammar.externals.push(ExternalToken {
        name: "COMMENT".to_string(),
        symbol_id: SymbolId(50),
    });

    // Add hidden external token (should not appear in NODE_TYPES)
    grammar.externals.push(ExternalToken {
        name: "_WHITESPACE".to_string(),
        symbol_id: SymbolId(51),
    });

    let mut symbol_to_index = std::collections::BTreeMap::new();
    for i in 0..52 {
        symbol_to_index.insert(SymbolId(i), i as usize);
    }
    let index_to_symbol: Vec<SymbolId> = (0..52).map(SymbolId).collect();

    let parse_table = ParseTable {
        state_count: 1,
        symbol_to_index: symbol_to_index.clone(),
        index_to_symbol,
        symbol_count: 52,
        action_table: vec![vec![vec![Action::Error]; 52]; 1],
        goto_table: vec![vec![StateId(0); 52]; 1],
        rules: vec![],
        nonterminal_to_index: std::collections::BTreeMap::new(),
        eof_symbol: SymbolId(0),
        start_symbol: SymbolId(1),
        grammar: grammar.clone(),
        initial_state: StateId(0),
        token_count: 49,
        external_token_count: 2,
        lex_modes: vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0
            };
            1
        ],
        extras: vec![],
        dynamic_prec_by_rule: vec![],
        rule_assoc_by_rule: vec![],
        alias_sequences: vec![],
        field_names: vec![],
        field_map: std::collections::BTreeMap::new(),
        symbol_metadata: vec![
            SymbolMetadata {
                name: "EOF".to_string(),
                is_visible: false,
                is_named: false,
                is_supertype: false,
                // Additional fields required by GLR core API contracts
                is_terminal: true, // EOF is typically a terminal
                is_extra: false,
                is_fragile: false,
                symbol_id: SymbolId(0), // Will be overwritten by loop logic
            };
            52
        ],
        external_scanner_states: vec![],
        goto_indexing: GotoIndexing::NonterminalMap,
    };
    let generator = StaticLanguageGenerator::new(grammar, parse_table);

    let node_types_json = generator.generate_node_types();

    // Verify COMMENT appears but _WHITESPACE doesn't
    assert!(node_types_json.contains("\"type\": \"COMMENT\""));
    assert!(node_types_json.contains("\"named\": true"));
    assert!(!node_types_json.contains("_WHITESPACE"));
}

#[test]
fn test_external_scanner_state_computation() {
    // Test that external scanner states are correctly computed
    // In a real implementation, this would be computed from the parse table
    let mut grammar = Grammar::new("markdown".to_string());

    grammar.externals.push(ExternalToken {
        name: "CODE_BLOCK".to_string(),
        symbol_id: SymbolId(200),
    });

    grammar.externals.push(ExternalToken {
        name: "HTML_BLOCK".to_string(),
        symbol_id: SymbolId(201),
    });

    let scanner_gen = ExternalScannerGenerator::new(grammar);

    // Test state bitmap generation for 3 states
    let state_bitmap = scanner_gen.generate_state_bitmap(3);

    assert_eq!(state_bitmap.len(), 3);
    assert_eq!(state_bitmap[0].len(), 2);

    // Currently all tokens are valid in all states
    // TODO: Compute actual validity from parse table
    for state in &state_bitmap {
        assert!(state.iter().all(|&valid| valid));
    }
}
