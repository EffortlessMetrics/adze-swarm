//! Generated fixtures for stack-aware GLR streaming lexing (#857, #888).

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

use adze::decoder::decode_parse_table;
use adze::glr_streaming_internal_lexer::{
    StreamingInternalLexError, lex_generated_internal_at, make_generated_internal_streaming_lexer,
};
use adze::glr_streaming_lex_contract::{
    StreamingLexContractViolationKind, audit_fixed_mode_pretokenization_bridge,
    distinct_internal_lex_states, external_scanner_mask_union_covers_active_stacks,
    required_lex_modes_for_active_stacks, tokenize_with_fixed_mode_bridge,
};
use adze::glr_streaming_runtime::{
    TrueGlrParseRoute, last_true_glr_parse_route, prepare_streaming_parse_table,
};
use adze::pure_parser::TSLanguage;
use adze_example::ambiguous_expr::grammar as ambiguous_expr_grammar;
use adze_example::external_word_example::grammar as external_word_grammar;
use adze_example::streaming_lex_modes::grammar as streaming_lex_modes_grammar;
use adze_glr_core::conflict_inspection::cell_has_conflict;
use adze_glr_core::{Action, Driver, build_lex_modes_from_usable_lookahead};
use adze_ir::StateId;
use core::ffi::c_void;

fn streaming_lex_modes_language() -> &'static TSLanguage {
    streaming_lex_modes_grammar::language()
}

fn streaming_lex_modes_contract_table() -> adze_glr_core::ParseTable {
    let language = streaming_lex_modes_language();
    prepare_streaming_parse_table(language, decode_parse_table(language))
}

fn contains_shift_reduce(cell: &[Action]) -> bool {
    let has_shift = cell.iter().any(|action| matches!(action, Action::Shift(_)));
    let has_reduce = cell
        .iter()
        .any(|action| matches!(action, Action::Reduce(_)));
    has_shift && has_reduce
}

#[test]
fn streaming_lex_modes_generated_abi_exposes_at_least_two_lex_states() {
    let table = streaming_lex_modes_contract_table();
    let distinct = distinct_internal_lex_states(&table);
    assert!(
        distinct.len() >= 2,
        "fixture must expose >=2 internal lex states for contract proof; got {distinct:?}"
    );
}

#[test]
fn streaming_lex_modes_fixed_mode_bridge_ignores_distinct_lex_states() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let distinct = distinct_internal_lex_states(&table);

    assert!(
        distinct.len() >= 2,
        "precondition: fixture exposes multiple lex states"
    );

    let violations = audit_fixed_mode_pretokenization_bridge(language, &table, b"1+2\n".as_slice());
    assert!(
        violations.iter().any(|violation| {
            matches!(
                violation.kind,
                StreamingLexContractViolationKind::FixedStateZeroPretokenization
                    | StreamingLexContractViolationKind::HardCodedAsciiWhitespaceSkip
            )
        }),
        "audit should flag fixed-bridge contract violations: {violations:?}"
    );
}

#[test]
fn test_fixed_mode_bridge_rejects_an_out_of_mode_operator() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let source = b"1+2\n";

    let violations = audit_fixed_mode_pretokenization_bridge(language, &table, source);
    assert!(
        violations.iter().any(|violation| {
            violation.kind == StreamingLexContractViolationKind::HardCodedAsciiWhitespaceSkip
        }),
        "meaningful newline fixture should flag hard-coded ASCII skip: {violations:?}"
    );

    let lex_fn = language
        .lex_fn
        .expect("streaming_lex_modes fixture should expose generated lexer");
    // The union harness can see the operator. This exact input must still
    // distinguish the legacy state-zero control from that wider search.
    let tokens = adze::__private::lex_with_language_fn(language, lex_fn, source).unwrap();
    assert_eq!(
        tokens
            .iter()
            .map(|token| (token.text.as_str(), token.byte_offset))
            .collect::<Vec<_>>(),
        [("1", 0), ("+", 1), ("2", 2)]
    );
    let errors = tokenize_with_fixed_mode_bridge(language, lex_fn, source)
        .expect_err("state-zero mode cannot lex an operator after the initial number");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].start..errors[0].end, 1..2);
    assert!(matches!(
        &errors[0].reason,
        adze::errors::ParseErrorReason::UnexpectedToken(message)
            if message == "unexpected token while lexing"
    ));
}

#[test]
fn streaming_lex_modes_meaningful_newline_preserves_selected_parse_under_glr() {
    let parsed = streaming_lex_modes_grammar::parse("1+2\n");
    assert!(
        parsed.is_ok(),
        "streaming contract expects selected parse to succeed for fixture line: {parsed:?}"
    );
    assert_eq!(
        last_true_glr_parse_route(),
        Some(TrueGlrParseRoute::StreamingDriver),
        "conflicted generated fixture must route through streaming driver"
    );
}

#[test]
fn streaming_lex_modes_meaningful_newline_survives_tokenization() {
    let document = streaming_lex_modes_grammar::parse_document("1+2\n")
        .expect("streaming parse_document should preserve newline-separated input");
    let root_range = document.tree().root().byte_range();
    assert!(
        root_range.end >= 4,
        "newline byte should survive streaming lexing in document span: {root_range:?}"
    );
    assert_eq!(
        last_true_glr_parse_route(),
        Some(TrueGlrParseRoute::StreamingDriver),
        "fixture tokenization proof should execute through streaming driver routing"
    );
}

#[test]
fn streaming_lex_modes_route_gate_routes_through_streaming_driver() {
    let language = streaming_lex_modes_language();
    let table = decode_parse_table(language);
    assert!(
        adze::glr_streaming_runtime::should_route_conflict_table_through_streaming_driver(
            language, &table
        ),
        "streaming_lex_modes must route through streaming driver after bridge removal (#892)"
    );
}

#[test]
fn reduce_reduce_route_gate_routes_through_streaming_driver() {
    let language = adze_example::reduce_reduce::grammar::language();
    let table = decode_parse_table(language);
    assert!(
        adze::glr_streaming_runtime::should_route_conflict_table_through_streaming_driver(
            language, &table
        ),
        "reduce/reduce fixtures route through streaming driver after Gate A equivalence (#892)"
    );
}

#[test]
fn ambiguous_expr_route_gate_routes_through_streaming_driver() {
    let language = ambiguous_expr_grammar::language();
    let table = decode_parse_table(language);
    assert!(
        adze::glr_streaming_runtime::should_route_conflict_table_through_streaming_driver(
            language, &table
        ),
        "ambiguous_expr routes through streaming driver after Gate A equivalence (#892)"
    );
}

#[test]
fn streaming_lex_modes_diverged_stacks_require_distinct_lex_modes_at_conflict() {
    let table = streaming_lex_modes_contract_table();
    let mut conflict_states = Vec::new();

    for (state_idx, row) in table.action_table.iter().enumerate() {
        for cell in row {
            if cell_has_conflict(cell) && contains_shift_reduce(cell) {
                conflict_states.push(StateId(state_idx as u16));
            }
        }
    }

    assert!(
        !conflict_states.is_empty(),
        "fixture must retain at least one GLR conflict state"
    );

    let mut saw_distinct_modes = false;
    for state in conflict_states {
        let shift_targets = table.action_table[state.0 as usize]
            .iter()
            .flat_map(|cell| {
                cell.iter().filter_map(|action| match action {
                    Action::Shift(target) => Some(*target),
                    _ => None,
                })
            })
            .collect::<Vec<_>>();

        if shift_targets.len() < 2 {
            continue;
        }

        let modes = required_lex_modes_for_active_stacks(&table, &shift_targets);
        if modes.len() >= 2 {
            saw_distinct_modes = true;
            break;
        }
    }

    assert!(
        saw_distinct_modes,
        "fixture must include a conflict where shift targets require distinct lex modes"
    );
}

#[test]
fn streaming_lex_modes_extras_are_grammar_defined_not_hard_coded_ascii() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let source = b"1 + 2\n";

    let violations = audit_fixed_mode_pretokenization_bridge(language, &table, source);
    assert!(
        violations.iter().any(|violation| {
            violation.kind == StreamingLexContractViolationKind::HardCodedAsciiWhitespaceSkip
        }),
        "inline spaces should be handled by grammar extras, not bridge hard-coded skip: {violations:?}"
    );
}

#[test]
fn streaming_lex_modes_external_scanner_mask_union_contract() {
    let language = external_word_grammar::language();
    let table = prepare_streaming_parse_table(language, decode_parse_table(language));

    let active_states = (0..table.state_count)
        .map(|state| StateId(state as u16))
        .filter(|state| table.lex_mode(*state).external_lex_state != 0)
        .collect::<Vec<_>>();

    assert!(
        !active_states.is_empty(),
        "fixture must exercise at least one active external mask"
    );

    assert!(
        external_scanner_mask_union_covers_active_stacks(&table, &active_states),
        "external scanner mask union must cover each active stack"
    );
}

#[test]
fn streaming_lex_modes_streaming_driver_contract_smoke_uses_contract_table() {
    let table = streaming_lex_modes_contract_table();
    assert!(
        distinct_internal_lex_states(&table).len() >= 2,
        "contract table must expose multiple lex modes before driver integration"
    );

    let mut driver = Driver::new(&table);
    let (lexer, failure) = make_generated_internal_streaming_lexer(streaming_lex_modes_language());
    let source = "1 + 2\n";
    let forest = driver
        .parse_streaming(source, lexer, None::<fn(&str, usize, &[bool], _) -> _>)
        .expect("generated lexer and driver must consume the complete line");
    assert_eq!(failure.get(), None);
    let view = forest.view();
    assert!(!view.roots().is_empty());
    for &root in view.roots() {
        let span = view.span(root);
        assert_eq!(span.start..span.end, 0..source.len() as u32);
    }
}

#[test]
fn streaming_lex_modes_ambiguous_expr_fixture_retains_conflicts_for_ladder() {
    let language = ambiguous_expr_grammar::language();
    let mut table = decode_parse_table(language);
    table.lex_modes =
        build_lex_modes_from_usable_lookahead(&table.action_table, &table.external_scanner_states);

    let has_conflict = table.action_table.iter().any(|row| {
        row.iter()
            .any(|cell| cell_has_conflict(cell) && contains_shift_reduce(cell))
    });
    assert!(
        has_conflict,
        "ambiguous_expr remains the GLR conflict baseline for later ladder slices"
    );
}

#[test]
fn streaming_lex_modes_generated_lexer_fn_is_available_for_adapter_slices() {
    let language = streaming_lex_modes_language();
    let lex_fn = language.lex_fn.expect("generated lexer fn");
    let _lex_fn: unsafe extern "C" fn(*mut c_void, adze::pure_parser::TSLexState) -> bool = lex_fn;
}

#[test]
fn test_streaming_adapter_licenses_newline_only_in_actual_lookahead_mode() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let initial_mode = table.lex_mode(table.initial_state);
    assert_eq!(
        lex_generated_internal_at(language, "1+2\n", 3, initial_mode),
        Err(StreamingInternalLexError::NoProgress { pos: 3 })
    );
    let newline = table
        .symbol_metadata
        .iter()
        .find(|metadata| metadata.is_terminal && metadata.name == "\n")
        .expect("fixture has an explicit newline terminal")
        .symbol_id;
    let column = table.symbol_to_index[&newline];
    // This is a unit check of an actually licensed mode, not a claim that
    // this row is reached by a parser walk over the source prefix.
    let state = table
        .action_table
        .iter()
        .position(|row| {
            row[column].iter().any(|action| {
                matches!(
                    action,
                    Action::Shift(_) | Action::Reduce(_) | Action::Accept
                )
            })
        })
        .expect("an actual ACTION row must license newline lookahead");
    let mode = table.lex_mode(StateId(state as u16));
    let token = lex_generated_internal_at(language, "1+2\n", 3, mode)
        .expect("licensed adapter mode should lex newline token")
        .expect("newline token expected at byte 3");
    assert_eq!(token.kind, column as u32);
    assert_eq!(token.start, 3);
    assert_eq!(token.end, 4);
}

#[test]
fn streaming_lex_modes_internal_adapter_does_not_hard_code_ascii_whitespace_skip() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let mode = table.lex_mode(StateId(0));

    // This grammar declares [ \t]+ as an extra. The initial mode licenses
    // numbers but not operators, so it stalls on '+' after that extra.
    let number = lex_generated_internal_at(language, "1 \t2", 1, mode)
        .expect("inline whitespace is a declared extra")
        .expect("number after the extra");
    assert_eq!(number.start..number.end, 3..4);
    assert_eq!(
        lex_generated_internal_at(language, "1 + 2", 1, mode),
        Err(StreamingInternalLexError::NoProgress { pos: 2 })
    );
    // A generic ASCII whitespace skip would wrongly accept these inputs.
    for source in ["1\n2", "1\r2", "1\x0c2"] {
        assert_eq!(
            lex_generated_internal_at(language, source, 1, mode),
            Err(StreamingInternalLexError::NoProgress { pos: 1 }),
            "{source:?}"
        );
    }
}

#[test]
fn streaming_lex_modes_internal_adapter_rejects_no_progress_structured_error() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let mode = table.lex_mode(StateId(0));

    let err = lex_generated_internal_at(language, "1+2@", 3, mode).expect_err("invalid byte");
    assert_eq!(
        err,
        StreamingInternalLexError::NoProgress { pos: 3 },
        "unexpected error: {err:?}"
    );
}

#[test]
fn streaming_lex_modes_internal_adapter_is_deterministic_for_position_and_mode() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let mode = table.lex_mode(StateId(0));

    let first = lex_generated_internal_at(language, "1+2", 0, mode).expect("first call");
    let second = lex_generated_internal_at(language, "1+2", 0, mode).expect("second call");
    assert_eq!(first, second);
}

#[test]
fn streaming_lex_modes_internal_adapter_closure_lexes_without_pretokenization() {
    let language = streaming_lex_modes_language();
    let table = streaming_lex_modes_contract_table();
    let mode = table.lex_mode(StateId(0));
    let (mut lexer, _) = make_generated_internal_streaming_lexer(language);

    let token = lexer("1+2", 0, mode).expect("adapter closure should lex first token");
    assert_eq!(token.start, 0);
    assert_eq!(token.end, 1);
}
