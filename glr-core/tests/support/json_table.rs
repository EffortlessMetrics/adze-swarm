//! Exercise the bridge CLI's wire format without linking a C grammar into
//! the GLR core. This fixture is used only by the opt-in JSON parity tests.

use adze_glr_core::{Action, LexMode, ParseRule, ParseTable, SymbolMetadata};
use adze_ir::{Grammar, RuleId, StateId, SymbolId};
use serde::Deserialize;
use std::{path::Path, process::Command};

#[derive(Deserialize)]
struct Table {
    symbol_count: usize,
    state_count: usize,
    token_count: usize,
    external_token_count: usize,
    start_symbol: u16,
    eof_symbol: u16,
    symbols: Vec<Symbol>,
    actions: Vec<Cell>,
    gotos: Vec<Goto>,
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
struct Symbol {
    name: String,
    visible: bool,
    named: bool,
}

#[derive(Deserialize)]
struct Cell {
    state: usize,
    symbol: usize,
    actions: Vec<Operation>,
}

#[derive(Deserialize)]
#[serde(tag = "k")]
enum Operation {
    S { state: u16, extra: bool, rep: bool },
    R { rule: u16 },
    A,
    V,
}

#[derive(Deserialize)]
struct Goto {
    state: usize,
    symbol: usize,
    next_state: u16,
}

#[derive(Deserialize)]
struct Rule {
    lhs: u16,
    rhs_len: u16,
}

pub fn symbol(table: &ParseTable, name: &str) -> SymbolId {
    table
        .symbol_metadata
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("missing JSON symbol {name:?}"))
        .symbol_id
}

pub fn load() -> ParseTable {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/ts-bridge/Cargo.toml");
    let output = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--locked", "--manifest-path"])
        .arg(manifest)
        .args(["--features", "with-grammars", "--bin", "extract-json"])
        .output()
        .expect("run extract-json");
    assert!(
        output.status.success(),
        "extract-json failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: Table = serde_json::from_slice(&output.stdout).expect("JSON parse table on stdout");
    let n = data.symbol_count;
    let states = data.state_count;
    let boundary = data.token_count + data.external_token_count;
    // The bridge adds an EOF sentinel above the grammar's own symbol IDs.
    assert_eq!(data.symbols.len() + 1, n);
    assert_eq!(usize::from(data.eof_symbol), n - 1);
    let mut table = ParseTable {
        grammar: Grammar::new("json".into()),
        initial_state: StateId(1), // Tree-sitter reserves state 0 for recovery.
        start_symbol: SymbolId(data.start_symbol),
        eof_symbol: SymbolId(data.eof_symbol),
        symbol_count: n,
        state_count: states,
        token_count: data.token_count,
        external_token_count: data.external_token_count,
        action_table: vec![vec![vec![]; n]; states],
        goto_table: vec![vec![StateId(u16::MAX); n]; states],
        lex_modes: vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0
            };
            states
        ],
        ..ParseTable::default()
    };
    for index in 0..n {
        let id = SymbolId(u16::try_from(index).unwrap());
        table.symbol_to_index.insert(id, index);
        table.index_to_symbol.push(id);
        if index >= boundary && id != table.eof_symbol {
            table.nonterminal_to_index.insert(id, index);
        }
    }
    for cell in data.actions {
        let id = table.index_to_symbol[cell.symbol];
        assert!(cell.symbol < boundary || id == table.eof_symbol);
        for action in cell.actions {
            table.action_table[cell.state][cell.symbol].push(match action {
                // In Tree-sitter's normal parse loop a repetition shift is
                // skipped. Taking it as well as the reduction creates spurious
                // trees for long lists and strings with several fragments.
                Operation::S { rep: true, .. } => continue,
                Operation::S { extra: true, .. } => {
                    if !table.extras.contains(&id) {
                        table.extras.push(id);
                    }
                    Action::Shift(StateId(cell.state as u16))
                }
                Operation::S { state, .. } => Action::Shift(StateId(state)),
                Operation::R { rule } => Action::Reduce(RuleId(rule)),
                Operation::A => Action::Accept,
                Operation::V => Action::Recover,
            });
        }
    }
    for edge in data.gotos {
        assert!((boundary..n - 1).contains(&edge.symbol));
        table.goto_table[edge.state][edge.symbol] = StateId(edge.next_state);
    }
    table.rules = data
        .rules
        .into_iter()
        .map(|r| ParseRule {
            lhs: SymbolId(r.lhs),
            rhs_len: r.rhs_len,
        })
        .collect();
    for (index, s) in data.symbols.into_iter().enumerate() {
        let symbol_id = table.index_to_symbol[index];
        table.symbol_metadata.push(SymbolMetadata {
            name: s.name,
            symbol_id,
            is_visible: s.visible,
            is_named: s.named,
            is_terminal: index < boundary,
            is_extra: table.extras.contains(&symbol_id),
            is_supertype: false,
            is_fragile: false,
        });
    }
    assert_eq!(table.start_symbol, symbol(&table, "document"));
    table
}
