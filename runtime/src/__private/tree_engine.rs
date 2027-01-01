//! Parses with `adze-engine`.

use super::Input;
use super::decoded_language::DecodedLanguage;
use crate::Extract;
use crate::document::{AdzeDocument, DocumentFieldSchema, DocumentRuntime, EngineTree, Source};
use crate::errors::{ParseError, ParseErrorReason};
use crate::pure_parser::TSLanguage;

pub(super) fn parse<T: Extract<T>>(
    input: &str,
    lang: &'static TSLanguage,
    decoded: &'static DecodedLanguage,
) -> Result<T, Vec<ParseError>> {
    let input = Input::from(input);
    let document = parse_document(input, lang, "", decoded, DocumentFieldSchema::Unavailable)?;
    document.prepare_tables();
    if let Some(stopped) = crate::parse_stop::requested_error() {
        return Err(vec![stopped]);
    }
    document.ast()
}

pub(super) fn parse_document(
    input: Input<'_>,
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
    if let Some(refused) =
        beyond_ambiguity_limit(input.text, lang, grammar_name, field_schema, decoded)
    {
        return Ok(refused);
    }
    #[cfg(feature = "ts-compat")]
    let older = (input.older).and_then(|older| older.for_text(input.text, symbols));
    #[cfg(not(feature = "ts-compat"))]
    let older = None;
    let (old_tree, source) = match older {
        Some((tree, source)) => (Some(tree), source),
        None => (None, Source::from(input.text.to_owned())),
    };
    // After a stop, `parse_stop::watched` replaces this error.
    let mut tree = EngineTree::parse(input.bytes, symbols, old_tree)
        .ok_or_else(|| refuse("the text is longer than 4 GiB"))?;
    tree.is_of_text = input.text.as_bytes() == input.bytes;
    let document = AdzeDocument::from_engine(
        source,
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
    let readings = decoded.for_readings();
    if readings.dispatch == super::EngineDispatch::DeterministicLr {
        return None;
    }
    let (dispatch, execution) = (readings.dispatch, readings.execution());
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
