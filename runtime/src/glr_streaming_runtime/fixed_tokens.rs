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
            u32::from(token.symbol_id.0),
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

    tokens.push((u32::from(table.eof_symbol.0), eof, eof));
    let mut driver = Driver::new(&table);
    record_route(TrueGlrParseRoute::FixedPretokenizationBridge);
    #[cfg(feature = "runtime-e2e")]
    crate::__private::engine_observation::record(
        crate::__private::engine_observation::Event::TokenInput,
    );
    let forest = driver.parse_tokens(tokens);
    failure.checkpoint = driver.input_checkpoint();
    failure.stack_limit = driver.active_stack_limit_failure();
    let forest = forest?;
    let view = forest.view();
    // Skipped whitespace can leave both a short root and an alternative
    // ending in a nullable child at physical EOF. A prefix cannot win the
    // tie-break or appear as a second complete interpretation.
    let mut complete = Vec::new();
    let mut furthest = 0;
    for &root in view.roots() {
        let end = view.span(root).end as usize;
        if end == input.len() {
            complete.push(root);
        }
        furthest = furthest.max(end);
    }
    if complete.is_empty() && !view.roots().is_empty() {
        return Err(unexpected(furthest, furthest));
    }
    materialize_roots(&forest, &complete, language, &table, &table.grammar)
}
