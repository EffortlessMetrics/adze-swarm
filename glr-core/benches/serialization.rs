//! Median timings for the 1,000-state table behind the aspirational
//! 50ms/10ms targets in `tests/test_serialization.rs`. The ignored test
//! asserts wall-clock limits from a single sample, which passes in
//! release and fails in debug; this bench reports the distribution so
//! the spec targets can be judged on CI hardware instead.

use adze_glr_core::{Action, LexMode, ParseTable, StateId, SymbolId};
use criterion::{Criterion, criterion_group, criterion_main};

fn large_table() -> ParseTable {
    let mut table = ParseTable {
        action_table: vec![
            vec![vec![Action::Shift(StateId(1))], vec![Action::Error]],
            vec![
                vec![Action::Reduce(adze_ir::RuleId(0))],
                vec![Action::Accept],
            ],
        ],
        goto_table: vec![vec![StateId(0)], vec![StateId(1)]],
        symbol_metadata: vec![],
        state_count: 2,
        symbol_count: 2,
        symbol_to_index: Default::default(),
        index_to_symbol: vec![SymbolId(0), SymbolId(1)],
        external_scanner_states: vec![vec![], vec![]],
        rules: vec![],
        nonterminal_to_index: Default::default(),
        goto_indexing: adze_glr_core::GotoIndexing::NonterminalMap,
        eof_symbol: SymbolId(0),
        start_symbol: SymbolId(1),
        grammar: Default::default(),
        initial_state: StateId(0),
        token_count: 1,
        external_token_count: 0,
        lex_modes: vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            },
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            },
        ],
        extras: vec![],
        dynamic_prec_by_rule: vec![],
        rule_assoc_by_rule: vec![],
        field_names: vec![],
        field_map: Default::default(),
        alias_sequences: vec![],
    };
    table.state_count = 1000;
    table.symbol_count = 100;
    table.action_table = vec![vec![vec![Action::Error]; 100]; 1000];
    table.goto_table = vec![vec![StateId(0); 100]; 1000];
    table
}

fn bench_serialization(c: &mut Criterion) {
    let table = large_table();
    let bytes = table.to_bytes().expect("serialize fixture");
    let mut group = c.benchmark_group("serialization_1000x100");
    group.bench_function("to_bytes", |b| b.iter(|| table.to_bytes().unwrap()));
    group.bench_function("from_bytes", |b| {
        b.iter(|| ParseTable::from_bytes(&bytes).unwrap())
    });
    group.finish();
}

criterion_group!(benches, bench_serialization);
criterion_main!(benches);
