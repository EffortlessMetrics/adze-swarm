//! Independent semantic checks for the table fixture, all outside timed loops.
use super::{
    AbiLanguageBuilder, Action, Grammar, ParseTable, TableCompressor, build, grammar, helpers,
};
use adze_tablegen::compress::{CompressedGotoEntry, CompressedTables};

// Derive all six entries for this small, conflict-free grammar independently
// of compression and code generation. There are no extras or other reductions.
fn check_table(grammar: &Grammar, table: &ParseTable) -> Vec<Vec<u16>> {
    let mut rows = vec![Vec::new(); table.state_count];
    let column = |id| u16::try_from(table.symbol_to_index[&id]).unwrap();
    let mut state = table.initial_state;
    for name in ["a", "plus", "b"] {
        let (&id, _) = grammar.tokens.iter().find(|(_, t)| t.name == name).unwrap();
        let [Action::Shift(next)] = table.actions(state, id) else {
            panic!("missing shift of {name}")
        };
        rows[usize::from(state.0)].extend([column(id), next.0]);
        state = *next;
    }
    let [Action::Reduce(id)] = table.actions(state, table.eof_symbol) else {
        panic!("missing pair reduction")
    };
    let eof = column(table.eof_symbol);
    rows[usize::from(state.0)].extend([eof, 0x8000 | (id.0 + 1)]);
    let rule = &table.rules[usize::from(id.0)];
    assert_eq!(rule.rhs_len, 3);
    assert_eq!(Some(rule.lhs), grammar.start_symbol());
    let end = table.goto(table.initial_state, rule.lhs).unwrap();
    rows[usize::from(table.initial_state.0)].extend([column(rule.lhs), end.0]);
    assert_eq!(table.actions(end, table.eof_symbol), [Action::Accept]);
    rows[usize::from(end.0)].extend([eof, u16::MAX]);
    rows
}

// Structural validation checks bounds. This fixture also requires lossless
// rows, including every GOTO column even where the emitter reads the raw table.
fn check_compression(table: &ParseTable, packed: &CompressedTables) {
    let actions = &packed.action_table;
    let gotos = &packed.goto_table;
    assert_eq!(table.action_table.len(), table.state_count);
    assert_eq!(table.goto_table.len(), table.state_count);
    for state in 0..table.state_count {
        let range = |offsets: &[u16]| usize::from(offsets[state])..usize::from(offsets[state + 1]);
        let row = actions.data[range(&actions.row_offsets)]
            .iter()
            .map(|e| (usize::from(e.symbol), &e.action));
        let expected = table.action_table[state]
            .iter()
            .enumerate()
            .flat_map(|(i, cell)| cell.iter().map(move |a| (i, a)));
        assert!(row.eq(expected), "compressed ACTION row {state} changed");
        assert_eq!(actions.default_actions[state], Action::Error);
        let expanded = gotos.data[range(&gotos.row_offsets)].iter().flat_map(|e| {
            let (value, count) = match *e {
                CompressedGotoEntry::Single(value) => (value, 1),
                CompressedGotoEntry::RunLength { state, count } => (state, count),
            };
            std::iter::repeat_n(value, usize::from(count))
        });
        assert!(
            expanded.eq(table.goto_table[state].iter().map(|v| v.0)),
            "compressed GOTO row {state} changed"
        );
    }
    packed.validate(table).unwrap();
}

fn check_emission(abi: &str, rows: &[Vec<u16>]) {
    let mut offsets = vec!["0u32".to_owned()];
    let mut data = Vec::new();
    for row in rows {
        data.extend(row.iter().map(|word| format!("{word}u16")));
        offsets.push(format!("{}u32", data.len()));
    }
    let compact = abi.split_whitespace().collect::<String>();
    for (name, width, words) in [
        ("SMALL_PARSE_TABLE", 16, data),
        ("SMALL_PARSE_TABLE_MAP", 32, offsets),
    ] {
        let declaration = format!("pubstatic{name}:&[u{width}]=&[{}];", words.join(","));
        assert!(
            compact.contains(&declaration),
            "incorrect emitted {name}: expected {declaration}"
        );
    }
    for item in [
        "staticLANGUAGE:",
        "tree_sitter_perf_pair",
        "small_parse_table:SMALL_PARSE_TABLE.as_ptr()",
        "small_parse_table_map:SMALL_PARSE_TABLE_MAP.as_ptr()",
    ] {
        assert!(compact.contains(item), "missing {item}");
    }
}

fn compress(g: &Grammar, table: &ParseTable) -> CompressedTables {
    TableCompressor::new()
        .compress(
            table,
            &helpers::collect_token_indices(g, table),
            helpers::eof_accepts_or_reduces(table),
        )
        .unwrap()
}

fn emit(g: &Grammar, table: &ParseTable, packed: &CompressedTables) -> String {
    AbiLanguageBuilder::new(g, table)
        .with_compressed_tables(packed)
        .try_generate()
        .unwrap()
        .to_string()
}

pub(super) fn check() {
    let g = grammar();
    let table = build(&g);
    let rows = check_table(&g, &table);
    let packed = compress(&g, &table);
    check_compression(&table, &packed);
    check_emission(&emit(&g, &table, &packed), &rows);
}

#[test]
#[should_panic(expected = "compressed GOTO row")]
fn empty_goto_rows_prevent_measurement() {
    let g = grammar();
    let table = build(&g);
    let mut packed = compress(&g, &table);
    packed.goto_table.data.clear();
    packed.goto_table.row_offsets.fill(0);
    check_compression(&table, &packed);
}

#[test]
#[should_panic(expected = "incorrect emitted SMALL_PARSE_TABLE:")]
fn table_map_cannot_substitute_for_the_emitted_table() {
    let g = grammar();
    let table = build(&g);
    let abi = emit(&g, &table, &compress(&g, &table));
    let only_map = abi.replace("static SMALL_PARSE_TABLE :", "static WRONG_TABLE :");
    assert_ne!(abi, only_map);
    check_emission(&only_map, &check_table(&g, &table));
}
