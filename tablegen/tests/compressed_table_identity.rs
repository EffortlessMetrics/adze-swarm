//! Public compression validation must preserve the original automaton (#1060).
use adze_glr_core::{Action, FirstFollowSets, GotoIndexing, ParseTable, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, StateId, builder::GrammarBuilder};
use adze_tablegen::{
    CompressedTables, StaticLanguageGenerator, TableCompressor, collect_token_indices,
    compress::CompressedGotoEntry, eof_accepts_or_reduces,
};

fn compile(grammar: &Grammar) -> (ParseTable, CompressedTables) {
    let ff = FirstFollowSets::compute(grammar).unwrap();
    let table = build_lr1_automaton(grammar, &ff).unwrap();
    let packed = compress(grammar, &table);
    packed.validate(&table).unwrap();
    (table, packed)
}

fn compress(grammar: &Grammar, table: &ParseTable) -> CompressedTables {
    TableCompressor::new()
        .compress(
            table,
            &collect_token_indices(grammar, table),
            eof_accepts_or_reduces(table),
        )
        .unwrap()
}

fn pair() -> (ParseTable, CompressedTables) {
    let g = GrammarBuilder::new("compressed_pair")
        .token("a", "a")
        .token("plus", "+")
        .token("b", "b")
        .rule("pair", vec!["a", "plus", "b"])
        .start("pair")
        .try_build()
        .unwrap();
    let (table, packed) = compile(&g);
    assert!(
        table
            .goto(table.initial_state, g.start_symbol().unwrap())
            .is_some()
    );
    (table, packed)
}

#[test]
fn an_empty_goto_stream_cannot_replace_the_pair_transition() {
    let (table, mut packed) = pair();
    packed.goto_table.data.clear();
    packed.goto_table.row_offsets.fill(0);
    let error = packed
        .validate(&table)
        .expect_err("GOTO transition disappeared");
    assert!(error.to_string().contains("goto"), "{error}");
}

#[test]
fn a_changed_in_range_destination_is_not_the_same_goto() {
    let (table, mut packed) = pair();
    let dest = packed
        .goto_table
        .data
        .iter_mut()
        .find_map(|e| match e {
            CompressedGotoEntry::Single(id) if *id != u16::MAX => Some(id),
            _ => None,
        })
        .expect("pair GOTO");
    *dest = if *dest == 0 { 1 } else { 0 };
    assert!(packed.validate(&table).is_err());
}

#[test]
fn literal_and_run_segments_may_encode_the_same_cells_but_must_preserve_width() {
    let (table, mut packed) = pair();
    let mut literals = Vec::new();
    packed.goto_table.row_offsets.clear();
    for row in &table.goto_table {
        packed
            .goto_table
            .row_offsets
            .push(u16::try_from(literals.len()).unwrap());
        literals.extend(row.iter().map(|id| CompressedGotoEntry::Single(id.0)));
    }
    packed
        .goto_table
        .row_offsets
        .push(u16::try_from(literals.len()).unwrap());
    packed.goto_table.data = literals;
    packed.validate(&table).unwrap();
    let CompressedGotoEntry::Single(state) = packed.goto_table.data[0] else {
        unreachable!()
    };
    packed.goto_table.data[0] = CompressedGotoEntry::RunLength {
        state,
        count: u16::MAX,
    };
    assert!(packed.validate(&table).is_err());
}

fn shared_rules() -> (Grammar, ParseTable, CompressedTables, usize) {
    let mut g = GrammarBuilder::new("shared_reductions")
        .token("x", "x")
        .rule("root", vec!["left"])
        .rule("root", vec!["right"])
        .rule("left", vec!["x"])
        .rule("right", vec!["x"])
        .start("root")
        .try_build()
        .unwrap();
    for rule in g.rules.values_mut().flatten() {
        rule.production_id = ProductionId(7);
    }
    g.refresh_production_ids().unwrap();
    let (table, packed) = compile(&g);
    let index = packed
        .action_table
        .data
        .windows(2)
        .position(|entries| {
            let (Action::Reduce(a), Action::Reduce(b)) = (&entries[0].action, &entries[1].action)
            else {
                return false;
            };
            a != b && entries[0].symbol == entries[1].symbol
        })
        .expect("competing reductions");
    assert!(
        packed
            .action_table
            .row_offsets
            .windows(2)
            .any(|w| usize::from(w[0]) <= index && usize::from(w[1]) > index + 1)
    );
    (g, table, packed, index)
}

#[test]
fn shared_metadata_does_not_make_competing_reductions_interchangeable() {
    let (_, table, mut packed, i) = shared_rules();
    packed.action_table.data.swap(i, i + 1);
    assert!(packed.validate(&table).is_err(), "reordered reductions");
    packed.action_table.data[i].action = packed.action_table.data[i + 1].action.clone();
    assert!(packed.validate(&table).is_err(), "duplicated first rule");
}

#[test]
fn losing_one_alternative_fails_even_when_accept_is_unchanged() {
    let (_, table, mut packed, i) = shared_rules();
    packed.action_table.data.remove(i);
    for offset in &mut packed.action_table.row_offsets {
        if usize::from(*offset) > i {
            *offset -= 1;
        }
    }
    assert!(packed.validate(&table).is_err());
}

#[test]
fn explicit_nullable_start_accepts_the_same_competing_eof_reductions_in_a_fork() {
    let mut grammar = GrammarBuilder::new("empty_alternatives")
        .rule("entry", vec!["first"])
        .rule("entry", vec!["second"])
        .rule("first", vec![])
        .rule("second", vec![])
        .start("entry")
        .try_build()
        .unwrap();
    for rule in grammar.rules.values_mut().flatten() {
        rule.production_id = ProductionId(7);
    }
    grammar.refresh_production_ids().unwrap();
    let (mut table, original) = compile(&grammar);
    let eof = table.symbol_to_index[&table.eof_symbol];
    let reductions = table.action_table[0][eof].clone();
    assert!(
        matches!(reductions.as_slice(), [Action::Reduce(a), Action::Reduce(b)] if a != b),
        "{reductions:?}"
    );
    table.action_table[0][eof] = vec![Action::Fork(reductions)];
    original.validate(&table).unwrap();
    // The inference helper intentionally examines direct EOF actions only.
    assert!(!eof_accepts_or_reduces(&table));
    let mut generator = StaticLanguageGenerator::new(grammar, table);
    assert!(generator.compress_tables().is_err());
    generator.set_start_can_be_empty(true);
    generator.compress_tables().unwrap();
    generator
        .compressed_tables
        .as_ref()
        .unwrap()
        .validate(&generator.parse_table)
        .unwrap();
}

fn empty_prefix() -> (Grammar, ParseTable, usize) {
    let grammar = GrammarBuilder::new("empty_prefix")
        .token("bang", "!")
        .token("spare", "?")
        .rule("source_file", vec!["prefix", "bang"])
        .rule("prefix", vec![])
        .start("source_file")
        .try_build()
        .unwrap();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    assert!(!eof_accepts_or_reduces(&table));
    let bang = grammar
        .tokens
        .iter()
        .find(|(_, t)| t.name == "bang")
        .unwrap()
        .0;
    let col = table.symbol_to_index[bang];
    assert!(matches!(
        table.action_table[0][col].as_slice(),
        [Action::Reduce(_)]
    ));
    (grammar, table, col)
}

#[test]
fn a_nonempty_start_can_need_a_reduction_before_the_first_shift() {
    let (grammar, table, col) = empty_prefix();
    for mut table in [
        table.clone().remap_goto_to_direct_symbol_id(),
        table.remap_goto_to_nonterminal_map(),
    ] {
        let original = compress(&grammar, &table);
        original.validate(&table).unwrap();
        let actions = std::mem::take(&mut table.action_table[0][col]);
        table.action_table[0][col] = vec![Action::Fork(actions)];
        original.validate(&table).unwrap();
        let mut generator = StaticLanguageGenerator::new(grammar.clone(), table);
        generator.set_start_can_be_empty(false);
        generator.compress_tables().unwrap();
        generator
            .compressed_tables
            .as_ref()
            .unwrap()
            .validate(&generator.parse_table)
            .unwrap();
    }
}

#[test]
fn nullable_prefix_can_contain_multiple_reductions_and_a_nonempty_pop() {
    let grammar = GrammarBuilder::new("nested_prefix")
        .token("bang", "!")
        .rule("source_file", vec!["prefix", "bang"])
        .rule("prefix", vec!["left", "right"])
        .rule("left", vec![])
        .rule("right", vec![])
        .start("source_file")
        .try_build()
        .unwrap();
    let (table, packed) = compile(&grammar);
    assert!(!eof_accepts_or_reduces(&table));
    assert!(
        table
            .rules
            .iter()
            .any(|r| r.rhs_len == 2 && r.lhs != table.start_symbol)
    );
    packed.validate(&table).unwrap();
}

#[test]
fn normalized_repeat_needs_an_empty_list_before_items_or_the_tail() {
    let mut grammar = GrammarBuilder::new("list_prefix")
        .token("digit", "/[0-9]/")
        .token("bang", "!")
        .rule("source_file", vec!["digit", "bang"])
        .start("source_file")
        .try_build()
        .unwrap();
    let root = grammar.start_symbol().unwrap();
    let item = &mut grammar.rules.get_mut(&root).unwrap()[0].rhs[0];
    *item = adze_ir::Symbol::Repeat(Box::new(item.clone()));
    grammar.try_normalize().unwrap();
    let (table, _) = compile(&grammar);
    assert!(!eof_accepts_or_reduces(&table));
    let first = &table.action_table[0];
    for t in grammar.tokens.keys() {
        assert!(matches!(
            first[table.symbol_to_index[t]].as_slice(),
            [Action::Reduce(_)]
        ));
    }
}

#[test]
fn a_reduction_alone_is_not_a_reachable_shift() {
    let (grammar, table, col) = empty_prefix();
    let token_indices = collect_token_indices(&grammar, &table);
    let [Action::Reduce(rule)] = table.action_table[0][col].as_slice() else {
        unreachable!()
    };
    let lhs = table.rules[usize::from(rule.0)].lhs;
    let next = usize::from(table.goto(StateId(0), lhs).unwrap().0);
    let [Action::Shift(_)] = table.action_table[next][col].as_slice() else {
        unreachable!()
    };
    for mutation in [
        "missing",
        "different lookahead",
        "pop past start",
        "unknown rule",
        "cycle",
        "bad destination",
    ] {
        let mut edited = table.clone();
        match mutation {
            "missing" => edited.goto_table[0].fill(StateId(u16::MAX)),
            "different lookahead" => {
                let spare = grammar
                    .tokens
                    .iter()
                    .find(|(_, t)| t.name == "spare")
                    .unwrap()
                    .0;
                edited.action_table[next].swap(col, table.symbol_to_index[spare]);
            }
            "pop past start" => edited.rules[usize::from(rule.0)].rhs_len = 1,
            "unknown rule" => {
                edited.action_table[0][col] = vec![Action::Reduce(adze_ir::RuleId(u16::MAX))]
            }
            "cycle" => {
                edited.action_table[next][col] = vec![Action::Reduce(*rule)];
                edited.goto_table[next] = table.goto_table[0].clone();
            }
            "bad destination" => {
                edited.action_table[next][col] = vec![Action::Shift(StateId(u16::MAX))]
            }
            _ => unreachable!(),
        }
        let error = TableCompressor::new()
            .compress(&edited, &token_indices, false)
            .err()
            .expect(mutation);
        assert!(error.to_string().contains("State 0"), "{mutation}: {error}");
    }
}

#[test]
fn the_reachable_prefix_branch_need_not_be_the_first_reduction() {
    let grammar = GrammarBuilder::new("two_prefixes")
        .token("bang", "!")
        .rule("source_file", vec!["first", "bang"])
        .rule("source_file", vec!["second", "bang"])
        .rule("first", vec![])
        .rule("second", vec![])
        .start("source_file")
        .try_build()
        .unwrap();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let col = table.symbol_to_index[grammar.tokens.keys().next().unwrap()];
    let leaves = table.action_table[0][col].clone();
    let [Action::Reduce(a), Action::Reduce(b)] = leaves.as_slice() else {
        panic!("need competing empty reductions: {leaves:?}");
    };
    for dead in [a, b] {
        let mut edited = table.clone();
        let lhs = table.rules[usize::from(dead.0)].lhs;
        let state = table.goto(StateId(0), lhs).unwrap();
        edited.action_table[usize::from(state.0)][col].clear();
        edited.action_table[0][col] = vec![Action::Fork(leaves.clone())];
        compress(&grammar, &edited).validate(&edited).unwrap();
    }
}

#[test]
fn nested_fork_after_an_empty_prefix_is_refused_before_expansion() {
    let (grammar, mut table, col) = empty_prefix();
    let [Action::Reduce(rule)] = table.action_table[0][col].as_slice() else {
        unreachable!();
    };
    let lhs = table.rules[usize::from(rule.0)].lhs;
    let next = usize::from(table.goto(StateId(0), lhs).unwrap().0);
    let actions = std::mem::take(&mut table.action_table[next][col]);
    table.action_table[next][col] = vec![Action::Fork(vec![Action::Fork(actions)])];
    let result =
        TableCompressor::new().compress(&table, &collect_token_indices(&grammar, &table), false);
    let error = result.err().expect("reject the nested fork");
    assert!(error.to_string().contains("nested Action::Fork"), "{error}");
}

#[test]
fn cyclic_empty_prefix_cannot_expand_unbounded_pop_requests() {
    let (grammar, mut table, col) = empty_prefix();
    let [Action::Reduce(empty)] = table.action_table[0][col].as_slice() else {
        unreachable!()
    };
    let empty = *empty;
    let lhs = table.rules[usize::from(empty.0)].lhs;
    let next = usize::from(table.goto(StateId(0), lhs).unwrap().0);
    table.goto_table[next] = table.goto_table[0].clone();
    // Both columns explore the same self-edge and one wide pop. Each
    // finishes below the limit alone. Starting a second column must not
    // reset the search allowance.
    let spare = grammar
        .tokens
        .iter()
        .find(|(_, t)| t.name == "spare")
        .unwrap()
        .0;
    let other = table.symbol_to_index[spare];
    let wide = adze_ir::RuleId(table.rules.len().try_into().unwrap());
    table.rules.push(adze_glr_core::ParseRule {
        lhs: adze_ir::SymbolId(100),
        rhs_len: u16::MAX,
    });
    for column in [col, other] {
        table.action_table[0][column] = vec![Action::Reduce(empty)];
        table.action_table[next][column] = vec![Action::Reduce(empty), Action::Reduce(wide)];
    }
    let col = col.max(other);
    let result =
        TableCompressor::new().compress(&table, &collect_token_indices(&grammar, &table), false);
    let error = result.err().expect("bounded prefix admission").to_string();
    assert!(
        error.contains("initial reduction")
            && error.contains("262144")
            && error.contains(&format!("column {col}")),
        "{error}"
    );
}

#[test]
fn invalid_initial_fork_is_refused_before_state_zero_diagnostics() {
    let (mut table, _) = pair();
    let eof = table.symbol_to_index[&table.eof_symbol];
    for cell in &mut table.action_table[0] {
        cell.clear();
    }
    table.action_table[0][eof] = vec![Action::Fork(vec![Action::Fork(vec![Action::Accept])])];
    let result = TableCompressor::new().compress(&table, &[eof], true);
    let error = result.err().expect("reject nested action");
    assert!(error.to_string().contains("nested Action::Fork"), "{error}");
}

#[test]
fn later_rows_refuse_nested_forks_before_cloning_or_hashing() {
    let (mut table, _) = pair();
    let eof = table.symbol_to_index[&table.eof_symbol];
    let mut nested = Action::Accept;
    for _ in 0..1024 {
        nested = Action::Fork(vec![nested]);
    }
    let row = table.action_table.last_mut().unwrap();
    row[eof] = vec![nested];
    let result = TableCompressor::new()
        .compress_action_table_small(&table.action_table, &table.symbol_to_index);
    // Dismantle the fixture iteratively too, including on error.
    let mut value = table.action_table.last_mut().unwrap()[eof].pop().unwrap();
    while let Action::Fork(mut children) = value {
        value = children.pop().unwrap();
    }
    let error = result.expect_err("refuse nested forks in an ordinary row");
    assert!(error.to_string().contains("nested Action::Fork"), "{error}");
}

#[test]
fn malformed_token_indices_return_errors_in_every_build_profile() {
    let (table, _) = pair();
    let eof = table.symbol_to_index[&table.eof_symbol];
    let mut columns = vec![eof, usize::from(eof == 0)];
    columns.sort();
    columns.reverse();
    for indices in [vec![eof, eof], columns, vec![], vec![eof, usize::MAX]] {
        let result = TableCompressor::new().compress(&table, &indices, false);
        let error = result.err().expect("invalid token columns");
        assert!(error.to_string().contains("token_indices"), "{error}");
    }
}

#[test]
fn a_fork_and_its_ordered_leaf_stream_are_equivalent() {
    let (g, mut table, _, _) = shared_rules();
    let cell = table
        .action_table
        .iter_mut()
        .flatten()
        .find(|c| c.len() == 2)
        .expect("two reductions");
    let leaves = cell.clone();
    *cell = vec![Action::Fork(leaves.clone())];
    let packed = compress(&g, &table);
    packed.validate(&table).unwrap();
    for cell in table.action_table.iter_mut().flatten() {
        if matches!(cell.as_slice(), [Action::Fork(_)]) {
            *cell = vec![Action::Fork(vec![Action::Fork(leaves.clone())])];
            break;
        }
    }
    assert!(packed.validate(&table).is_err());
}

#[test]
fn an_in_range_action_column_substitution_is_refused() {
    let (table, mut packed) = pair();
    let shift = packed
        .action_table
        .data
        .iter_mut()
        .find(|entry| matches!(entry.action, Action::Shift(_)))
        .unwrap();
    assert!(table.symbol_count > 1);
    shift.symbol = u16::from(shift.symbol == 0);
    assert!(packed.validate(&table).is_err());
}

#[test]
fn mapped_and_direct_gotos_round_trip_in_their_own_layout() {
    // Declare the nonterminal first so its id cannot double as its
    // mapped column after the terminal partition.
    let grammar = GrammarBuilder::new("distinct_goto_columns")
        .rule("pair", vec!["a", "plus", "b"])
        .token("a", "a")
        .token("plus", "+")
        .token("b", "b")
        .start("pair")
        .try_build()
        .unwrap();
    let (mapped, original) = compile(&grammar);
    assert!(matches!(mapped.goto_indexing, GotoIndexing::NonterminalMap));
    let start = grammar.start_symbol().unwrap();
    let target = mapped.goto(mapped.initial_state, start).unwrap();
    let width = mapped.goto_table[0].len();
    assert_ne!(usize::from(start.0), mapped.nonterminal_to_index[&start]);
    let direct = mapped.remap_goto_to_direct_symbol_id();
    assert!(matches!(direct.goto_indexing, GotoIndexing::DirectSymbolId));
    assert_ne!(width, direct.goto_table[0].len());
    assert_eq!(direct.goto(direct.initial_state, start), Some(target));
    assert!(original.validate(&direct).is_err());
    let mut packed = compress(&grammar, &direct);
    packed.validate(&direct).unwrap();
    packed.goto_table.row_offsets.fill(0);
    packed.goto_table.data.clear();
    assert!(packed.validate(&direct).is_err());
}

#[test]
fn absent_source_and_empty_packed_state_sets_cannot_validate_each_other() {
    let (mut table, mut packed) = pair();
    table.state_count = 0;
    table.action_table.clear();
    table.goto_table.clear();
    packed.action_table.default_actions.clear();
    packed.action_table.data.clear();
    packed.goto_table.data.clear();
    packed.action_table.row_offsets = vec![0];
    packed.goto_table.row_offsets = vec![0];
    assert!(packed.validate(&table).is_err());
}

#[test]
fn empty_action_columns_still_need_to_fit_the_symbol_domain() {
    let (mut table, packed) = pair();
    table.action_table[0].resize(table.index_to_symbol.len() + 1, vec![]);
    assert!(packed.validate(&table).is_err());
}

#[test]
fn empty_action_columns_still_need_a_representable_column_number() {
    let (mut table, packed) = pair();
    table.index_to_symbol.clear();
    packed.validate(&table).unwrap();
    table.symbol_count = usize::from(u16::MAX) + 2;
    table.action_table[0].resize(table.symbol_count, vec![]);
    assert!(packed.validate(&table).is_err());
}

#[test]
fn unreferenced_prefixes_are_refused_even_when_every_row_matches() {
    let (table, mut packed) = pair();
    let actions = &mut packed.action_table;
    actions.data.insert(0, actions.data[0].clone());
    for offset in &mut actions.row_offsets {
        *offset += 1;
    }
    assert!(packed.validate(&table).is_err(), "unused action prefix");

    let (table, mut packed) = pair();
    let gotos = &mut packed.goto_table;
    gotos.data.insert(0, gotos.data[0].clone());
    for offset in &mut gotos.row_offsets {
        *offset += 1;
    }
    assert!(packed.validate(&table).is_err(), "unused goto prefix");
}

#[test]
fn duplicate_action_in_a_complete_row_is_refused() {
    let (table, mut packed) = pair();
    let actions = &mut packed.action_table;
    actions.data.push(actions.data.last().unwrap().clone());
    *actions.row_offsets.last_mut().unwrap() += 1;
    let error = packed.validate(&table).expect_err("extra action");
    assert!(error.to_string().contains("trailing entries"), "{error}");
}

#[test]
fn malformed_source_dimensions_are_refused_without_panicking() {
    let (mut table, packed) = pair();
    table.action_table.pop();
    assert!(packed.validate(&table).is_err());
    let (mut table, packed) = pair();
    table.goto_table.pop();
    assert!(packed.validate(&table).is_err());
}

#[test]
fn state_count_without_room_for_the_end_offset_is_an_error() {
    let (mut table, packed) = pair();
    table.state_count = usize::MAX;
    assert!(packed.validate(&table).is_err());
}

#[test]
fn eof_column_cannot_wrap_onto_an_existing_terminal() {
    let (mut table, packed) = pair();
    table
        .symbol_to_index
        .insert(table.eof_symbol, usize::from(u16::MAX) + 1);
    assert!(packed.validate(&table).is_err());
}

#[test]
fn a_default_shift_does_not_match_explicit_only_compression() {
    let (table, mut packed) = pair();
    packed.action_table.default_actions[0] = Action::Shift(StateId(1));
    assert!(packed.validate(&table).is_err());
}
