//! Shared inputs for tests that generate language code.
#![allow(dead_code)]

use adze_glr_core::{FirstFollowSets, ParseTable, build_lr1_automaton};
use adze_ir::Grammar;
use adze_tablegen::StaticLanguageGenerator;

/// The table that adze's build would use for an already flat `grammar`.
pub fn table_for(grammar: &Grammar) -> ParseTable {
    let sets = FirstFollowSets::compute(grammar).expect("FIRST/FOLLOW");
    build_lr1_automaton(grammar, &sets)
        .expect("LR(1) table")
        .normalize_eof_to_zero()
        .with_detected_goto_indexing()
}

/// Normalize `grammar` and build its table the way adze's build does.
pub fn with_table(mut grammar: Grammar) -> (Grammar, ParseTable) {
    let sets = FirstFollowSets::compute_normalized(&mut grammar).expect("FIRST/FOLLOW");
    let table = build_lr1_automaton(&grammar, &sets)
        .expect("LR(1) table")
        .normalize_eof_to_zero()
        .with_detected_goto_indexing();
    (grammar, table)
}

/// A generator holding `grammar` and the table built from it.
pub fn generator(grammar: Grammar) -> StaticLanguageGenerator {
    let (grammar, table) = with_table(grammar);
    StaticLanguageGenerator::new(grammar, table)
}

/// Generated code, which must define the language rather than refuse it.
pub fn language_code(generator: &StaticLanguageGenerator) -> String {
    let code = generator.generate_language_code().to_string();
    assert!(!code.contains("compile_error !"), "{code}");
    code
}

/// Whether the generated NUL-terminated name arrays include `name`.
/// The generator writes symbol and field names as byte arrays.
pub fn has_name(code: &str, name: &str) -> bool {
    let bytes: Vec<String> = name
        .bytes()
        .chain([0])
        .map(|byte| format!("{byte}u8"))
        .collect();
    code.contains(&format!("[{}]", bytes.join(" , ")))
}
