//! Legacy, bare ABI tables have no producer identity sidecar. Resolve the
//! parser start separately from the historical source_file document wrapper.
#![cfg(all(feature = "glr", feature = "pure-rust"))]

use adze::decoder::decode_parse_table;
use adze::pure_parser::TSLanguage;
use adze_glr_core::Action;
use adze_ir::SymbolId;

fn assert_accepting_start(language: &'static TSLanguage) {
    let mut table = decode_parse_table(language);
    let start = table.start_symbol;
    let column = table.symbol_to_index[&start];
    let initial = usize::from(table.initial_state.0);
    let state = table.goto_table[initial][column];
    assert_ne!(state.0, 0, "start {start:?} needs an initial GOTO");
    assert!(
        table
            .actions(state, table.eof_symbol)
            .contains(&Action::Accept)
    );
    assert_eq!(table.grammar.explicit_start_symbol(), Some(start));
    assert_eq!(table.grammar.document_start_symbol, None);
    adze::__private::align_true_glr_parse_table_to_language_symbols(language, &mut table);
    let dense = SymbolId(u16::try_from(column).unwrap());
    assert_eq!(table.start_symbol, dense);
    assert_eq!(table.grammar.explicit_start_symbol(), Some(dense));
    assert_eq!(table.goto(table.initial_state, dense), Some(state));
    assert!(
        table
            .actions(state, table.eof_symbol)
            .contains(&Action::Accept)
    );
}

#[test]
fn test_legacy_raw_tables_use_the_accepting_production_for_execution() {
    assert_accepting_start(adze_example::ambiguous_expr::grammar::language());
    assert_accepting_start(adze_example::reduce_reduce::grammar::language());
}

#[test]
fn test_legacy_sparse_public_ids_do_not_classify_nonterminals_by_number() {
    let mut language = *adze_example::ambiguous_expr::grammar::language();
    let mut symbols = (0..language.symbol_count)
        .map(|column| u16::try_from(1000 + column * 7).unwrap())
        .collect::<Vec<_>>();
    let original = decode_parse_table(adze_example::ambiguous_expr::grammar::language());
    let expr = original
        .symbol_metadata
        .iter()
        .position(|s| s.name == "Expr")
        .unwrap();
    symbols[expr] = 1;
    symbols[usize::from(language.eof_symbol)] = 0;
    language.public_symbol_map = symbols.leak().as_ptr();
    let language = Box::leak(Box::new(language));
    assert_accepting_start(language);
    let table = decode_parse_table(language);
    assert_eq!(table.start_symbol, SymbolId(1));
    let root = table
        .symbol_metadata
        .iter()
        .find(|s| s.name == "source_file")
        .unwrap();
    assert!(u32::from(root.symbol_id.0) > language.symbol_count);
    let doc = adze::__private::parse_document("1+2", || language, "sparse_expr").unwrap();
    assert_eq!(doc.tree().root().symbol_id(), root.symbol_id);
    assert_eq!(doc.tree().root().kind_name(), Some("source_file"));
}

#[test]
fn test_legacy_document_wrapper_keeps_its_public_source_file_identity() {
    let language = adze_example::ambiguous_expr::grammar::language();
    let table = decode_parse_table(language);
    let document_root = table
        .symbol_metadata
        .iter()
        .find(|s| s.name == "source_file")
        .unwrap();
    for source in ["1+2", "1+", ""] {
        let doc = adze::__private::parse_document(source, || language, "legacy_expr").unwrap();
        assert_eq!(doc.tree().root().symbol_id(), document_root.symbol_id);
        assert_eq!(doc.tree().root().kind_name(), Some("source_file"));
        assert_eq!(doc.tree().root().byte_range(), 0..source.len());
    }
}
