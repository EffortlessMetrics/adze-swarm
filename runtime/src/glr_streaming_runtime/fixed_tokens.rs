//! Compatibility lexer for synthetic languages without a generated lexer.

use adze_glr_core::{
    Driver, ParseTable,
    driver::{GlrError, GlrUnexpectedToken},
};
use adze_ir::Grammar;

use super::{
    FailureContext, StreamingGlrParseResult, TrueGlrParseRoute, materialize_roots, record_route,
};
use crate::pure_parser::TSLanguage;

/// Synthetic grammars have no generated lexer or stack-dependent lexical
/// modes. Finish the compatibility lexer before admitting EOF. A real
/// lexical failure must never turn the preceding tokens into a parse.
pub(super) fn parse(
    input: &str,
    language: &'static TSLanguage,
    mut table: ParseTable,
    grammar: &Grammar,
    failure: &mut FailureContext,
) -> Result<StreamingGlrParseResult, GlrError> {
    let offset = |pos| {
        u32::try_from(pos).map_err(|_| {
            GlrError::Lex(format!(
                "synthetic token offset {pos} exceeds the driver range"
            ))
        })
    };
    let eof = offset(input.len())?;
    table.grammar = grammar.clone();
    crate::__private::align_true_glr_parse_table_to_language_symbols(language, &mut table);
    let mut lexer =
        crate::glr_lexer::GLRLexer::new(&table.grammar, input.to_owned()).map_err(GlrError::Lex)?;
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token() {
        tokens.push((
            token.symbol_id,
            offset(token.byte_offset)?,
            offset(token.byte_offset + token.byte_length)?,
        ));
    }
    let unexpected = |start, end| {
        GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
            byte_start: start,
            byte_end: end,
            found: None,
            found_is_eof: false,
            expected: Vec::new(),
        }))
    };
    if let Some((start, end)) = lexer.invalid_span() {
        return Err(unexpected(start, end));
    }

    let final_token = (u32::from(table.eof_symbol.0), eof, eof);
    let mut driver = Driver::new(&table);
    record_route(TrueGlrParseRoute::FixedPretokenizationBridge);
    #[cfg(feature = "runtime-e2e")]
    crate::__private::engine_observation::record(
        crate::__private::engine_observation::Event::TokenInput,
    );
    let supplied = tokens
        .iter()
        .map(|&(symbol, start, end)| (u32::from(symbol.0), start, end));
    let forest = driver.parse_tokens(supplied.chain([final_token]));
    failure.checkpoint = driver.input_checkpoint();
    failure.stack_limit = driver.active_stack_limit_failure();
    let forest = forest?;
    let view = forest.view();
    // A nullable tail at physical EOF outranks a shorter root even if
    // the rest of the input is trivia. Only compare equally far roots.
    let roots = view.roots();
    let Some(furthest) = roots.iter().map(|&root| view.span(root).end).max() else {
        return materialize_roots(&forest, roots, language, &table, &table.grammar);
    };
    if furthest != eof {
        // Same-state extra shifts consume tokens without growing the
        // semantic span. Require a contiguous suffix of those tokens.
        // Whitespace skipped by the compatibility lexer leaves a gap.
        let mut covered = furthest;
        for &(symbol, start, end) in &tokens {
            if end <= furthest {
                continue;
            }
            if start != covered
                || !(table.extras.contains(&symbol) || table.grammar.extras.contains(&symbol))
            {
                break;
            }
            covered = end;
        }
        if covered != eof {
            return Err(unexpected(covered as usize, covered as usize));
        }
    }
    let complete = roots
        .iter()
        .copied()
        .filter(|&root| view.span(root).end == furthest)
        .collect::<Vec<_>>();
    materialize_roots(&forest, &complete, language, &table, &table.grammar)
}
