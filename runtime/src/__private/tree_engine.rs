//! Parses with `adze-engine`.

use super::decoded_language::DecodedLanguage;
use crate::Extract;
use crate::document::{AdzeDocument, DocumentFieldSchema, DocumentRuntime, EngineTree};
use crate::errors::{ParseError, ParseErrorReason};
use crate::pure_parser::TSLanguage;

pub(super) fn parse<T: Extract<T>>(
    input: &str,
    lang: &'static TSLanguage,
    decoded: &'static DecodedLanguage,
) -> Result<T, Vec<ParseError>> {
    parse_document(input, lang, "", decoded, DocumentFieldSchema::Unavailable)?.ast()
}

pub(super) fn parse_document(
    input: &str,
    lang: &'static TSLanguage,
    grammar_name: &str,
    decoded: &'static DecodedLanguage,
    field_schema: DocumentFieldSchema,
) -> Result<AdzeDocument, Vec<ParseError>> {
    let refuse = |message: &str| {
        vec![ParseError {
            reason: ParseErrorReason::UnexpectedToken(message.to_owned()),
            start: 0,
            end: 0,
            expected: Vec::new(),
        }]
    };
    let symbols = (decoded.engine.as_ref())
        .ok_or_else(|| refuse("the language has no tables for its engine"))?;
    #[cfg(feature = "glr")]
    if let Some(refused) = beyond_ambiguity_limit(input, lang, grammar_name, field_schema, decoded)
    {
        return Ok(refused);
    }
    let tree = EngineTree::parse(input, symbols, None)
        .ok_or_else(|| refuse("the text is longer than 4 GiB"))?;
    let document = AdzeDocument::from_engine(
        input.to_owned(),
        tree,
        DocumentRuntime {
            language_name: grammar_name,
            grammar: &decoded.table.grammar,
            parse_table: &decoded.table,
            field_schema,
            pure_language: Some(lang),
            shared_metadata: Some(&decoded.metadata),
        },
    );
    #[cfg(feature = "glr")]
    let document = document.with_later_ambiguities(super::LaterAmbiguities {
        language: lang,
        decoded,
        selected: None,
    });
    Ok(document)
}

/// The engine follows few readings at a time and has no use for a limit. But a
/// caller who sets one wants text with more readings refused, so count them.
#[cfg(feature = "glr")]
fn beyond_ambiguity_limit(
    input: &str,
    lang: &'static TSLanguage,
    grammar_name: &str,
    field_schema: DocumentFieldSchema,
    decoded: &'static DecodedLanguage,
) -> Option<AdzeDocument> {
    if crate::ambiguity_budget::ambiguity_limit() == usize::MAX {
        return None;
    }
    let (dispatch, execution) = decoded.ambiguity_search()?;
    let failures = crate::glr_streaming_runtime::parse_dispatched_glr(
        input,
        lang,
        execution,
        dispatch,
        crate::glr_streaming_runtime::Ambiguities::Skip,
    )
    .err()?;
    let Some(ParseErrorReason::GlrStackLimit { limit }) =
        failures.last().map(|failure| &failure.error.reason)
    else {
        return None;
    };
    let limit = crate::document::StreamingRejection::StackLimit(*limit);
    let indexed = super::IndexedSource::new(input);
    let diagnostics = failures
        .into_iter()
        .map(|failure| {
            let message = failure.error.to_string();
            super::streaming_diagnostic(&indexed, failure, message)
        })
        .collect();
    let tables = super::GlrTables {
        grammar: &decoded.table.grammar,
        parse_table: &decoded.table,
        execution,
        shared_metadata: Some(&decoded.metadata),
    };
    Some(
        super::glr_failure_document(
            &indexed,
            lang,
            grammar_name,
            field_schema,
            tables,
            diagnostics,
        )
        .with_streaming_rejection(limit),
    )
}
